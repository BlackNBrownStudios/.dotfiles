# shellcheck shell=bash
# The setup and stubs tests/unit/claude_acct/claude_acct_*.bats all load (claude_acct_cancel_ci.bats has its own), so CI shards can spread the files.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/tool_text'
  load '../../helpers/sandbox'
  sandbox_init basic
  ACCT="$REPO_ROOT/.local/bin/claude-acct"
  ALT="$HOME/.claude-alt"
  mkdir -p "$HOME/.claude" "$ALT" "$XDG_CACHE_HOME/claude-acct" "$SANDBOX/proc"
  # The host's own claude processes count as live sessions, which now move the rank.
  export CLAUDE_ACCT_PROC="$SANDBOX/proc"
  export CLAUDE_ACCT_CONFIG="$SANDBOX/accounts"
  # the verdicts below are at a week held to its reset, a standing 0 over pace.conf's allowance,
  # which has its own tests (settings.bats pins the row format), and every test source alerts over pace
  # (source.ALERT all: the registry default names the shipped sources, not these)
  export SETTINGS_OVERRIDES="$SANDBOX/overrides" SETTINGS_BIN="$REPO_ROOT/.local/bin/settings"
  printf 'pace.BURN_OVER_PCT|0|0||test\nsource.ALERT|all|0||test\n' > "$SETTINGS_OVERRIDES"
  # the verdicts below are at 5 points of slack and 10 kept back, held in a copy of pace.conf so a
  # verdict's arithmetic does not move when the shipped numbers do (10 and 7 since 2026-12-08)
  sed -e 's/^PACE_SLACK_PCT=.*/PACE_SLACK_PCT=5/' -e 's/^RESERVE_PCT=.*/RESERVE_PCT=10/' \
    "$REPO_ROOT/.config/claude-acct/pace.conf" > "$SANDBOX/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf"
  printf 'main -\nalt %s\n' "$ALT" > "$CLAUDE_ACCT_CONFIG"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  printf '#!/usr/bin/env bash\necho "2.1.0 (Claude Code)"\n' > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/curl" "$SANDBOX/bin/claude"
}

# session_rates RATE -- the queue-item and Claude session rates (pace.SESSION_RATE, pace.CLAUDE_SESSION_RATE)
# held at RATE as standing overrides, so a verdict's arithmetic does not move when pace.conf's numbers do
session_rates() { printf 'pace.SESSION_RATE|%s|0||test\npace.CLAUDE_SESSION_RATE|%s|0||test\n' "$1" "$1" >> "$SETTINGS_OVERRIDES"; }

# usage <account> <5h%> <7d%> [resets_at] -- a fresh cached answer from the usage endpoint;
# without resets_at the week counts as fully ahead
usage() {
  local resets=null
  [[ -n "${4:-}" ]] && resets="\"$4\""
  printf '{"five_hour":{"utilization":%s},"seven_day":{"utilization":%s,"resets_at":%s}}\n' "$2" "$3" "$resets" \
    > "$XDG_CACHE_HOME/claude-acct/$1.json"
}

# ratelimit_curl <header lines...> -- curl answers with these response headers (CRLF, as the API
# sends them); each call appends its argv to $SANDBOX/curl.argv and its stdin (the -K config) to
# curl.stdin. The Prometheus spend query lands there too, and reads the headers as no data.
ratelimit_curl() {
  { printf '#!/usr/bin/env bash\necho "$*" >> "$SANDBOX/curl.argv"; cat >> "$SANDBOX/curl.stdin"\n'
    printf 'printf "%%s\\r\\n" "HTTP/2 200"'
    printf ' %q' "$@"
    printf '\n'; } > "$SANDBOX/bin/curl"
  chmod +x "$SANDBOX/bin/curl"
  export SANDBOX
  # The probe's model is harnesses.json models.claude.haiku (private, so a fixture here).
  [ -n "${CLAUDE_ACCT_HARNESSES:-}" ] || {
    export CLAUDE_ACCT_HARNESSES="$SANDBOX/harnesses.json"
    echo '{"models":{"claude":{"haiku":"claude-probe-test"}},"harnesses":{}}' > "$CLAUDE_ACCT_HARNESSES"
  }
}

# acct_rust -- claude-acct's code, the fleet crate's src/acct and src/acct/park without their test
# modules (rust_text), for the guards that grep what it may never hold
acct_rust() {
  local s="$REPO_ROOT/.local/src/fleet/src" f
  f=("$s"/acct/*.rs "$s"/acct/park/*.rs)
  rust_text "${f[@]#"$s"/}"
}

# week <account> <used%> <hours-until-reset> -- a fresh answer with a weekly window, now at NOW
NOW=1800000000

week() {
  local resets
  resets=$(date -u -d "@$((NOW + $3 * 3600))" +%Y-%m-%dT%H:%M:%S.123456+00:00)
  printf '{"five_hour":null,"seven_day":{"utilization":%s,"resets_at":"%s"}}\n' "$2" "$resets" \
    > "$XDG_CACHE_HOME/claude-acct/$1.json"
}

# field <name> <jq>: from status --json's rows or room --json's accounts
field() { jq -r --arg a "$1" "if type == \"object\" then .accounts else . end | .[] | select(.name == \$a) | $2"; }

# live <dir> <n> [model] -- n claude processes running on that account (empty dir = main), started
# with --model <model> when one is given
live() {
  local i pid
  for ((i = 0; i < $2; i++)); do
    pid=$((40000 + $(ls "$CLAUDE_ACCT_PROC" | wc -l)))
    mkdir -p "$CLAUDE_ACCT_PROC/$pid"
    echo claude > "$CLAUDE_ACCT_PROC/$pid/comm"
    if [ -n "$1" ]; then printf 'CLAUDE_CONFIG_DIR=%s\0' "$1"; else : ; fi > "$CLAUDE_ACCT_PROC/$pid/environ"
    [ -z "${3:-}" ] || printf 'claude\0--model\0%s\0' "$3" > "$CLAUDE_ACCT_PROC/$pid/cmdline"
  done
}

# --- sources: codex, litellm keys and teams -------------------------------------------
# src_setup -- the sources file, the gateway url, and a curl that answers from $SANDBOX/gw. The key
# arrives on stdin (`-K -`), so the stub files the reply by it and records argv to prove the key is
# never on the command line.
src_setup() {
  export CLAUDE_ACCT_NOW=$NOW
  # claude-acct reads Prometheus in process (agent_core::prom) over the curl stub below.
  export CC_PROM_URL=http://prom.test
  export CLAUDE_ACCT_SOURCES="$SANDBOX/sources"
  export CLAUDE_ACCT_HARNESSES="$SANDBOX/harnesses.json"
  # the sources file is whitespace-separated, and $SANDBOX has a space in it: refs live beside it
  SRC="$BATS_TEST_TMPDIR"
  mkdir -p "$SANDBOX/gw" "$SRC/codex/2026/11"
  echo '{"gateway":{"url":"http://gw.test"},"harnesses":{}}' > "$CLAUDE_ACCT_HARNESSES"
  echo sk-lazer > "$SRC/lazer.key"
  echo sk-res > "$SRC/res.key"
  cat > "$SANDBOX/sources" <<EOS
# name kind ref [reserve=N] [rpm=N run_rpm=N] [parent=name]
codex   codex         $SRC/codex  reserve=5
lazer   litellm-team  $SRC/lazer.key
res     litellm-key   $SRC/res.key   parent=lazer
EOS
  cat > "$SANDBOX/bin/curl" <<'EOS'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/curl.argv"
hdr=; [[ " $* " == *" -K - "* ]] && hdr=$(cat)
echo "$hdr" >> "$SANDBOX/curl.stdin"
url=${*: -1}
key=${hdr##*Bearer }; key=${key%\"*}
case "$url" in
  */team/info*) cat "$SANDBOX/gw/team.json" ;;
  */key/info) cat "$SANDBOX/gw/$key.json" ;;
  */v1/messages/count_tokens) if [[ -f "$SANDBOX/gw/refused.$key" ]]; then cat "$SANDBOX/gw/refused.$key"; else echo '{"input_tokens":1}'; fi ;;
  */v1/model/info) cat "$SANDBOX/gw/model-info.json" 2>/dev/null || exit 22 ;;
  */v1/chat/completions) if [[ -f "$SANDBOX/gw/route-spent" ]]; then cat "$SANDBOX/gw/route-spent"; else echo '{"choices":[{"message":{"content":"x"}}]}'; fi ;;
  query=*litellm_deployment_state*) cat "$SANDBOX/gw/shed.json" 2>/dev/null || exit 22 ;;
  # store route-rpd (agent_core::prom) passes time= last, so its query is matched in the whole argv
  *) [[ "$*" == *litellm_proxy_total_requests* ]] && { cat "$SANDBOX/gw/rpd.json" 2>/dev/null || exit 22; exit 0; }; exit 22 ;;
esac
EOS
  chmod +x "$SANDBOX/bin/curl"
  export SANDBOX
}

# codex_log [-a] <rollout file> [epoch] -- write (or append) stdin to a rollout stamped at that time
# ($NOW by default), since only rollouts written within the week of now are read, and drop the
# cached codex reading.
codex_log() {
  local append=; [[ "$1" == -a ]] && { append=1; shift; }
  if [[ -n "$append" ]]; then cat >> "$1"; else cat > "$1"; fi
  touch -d "@${2:-$NOW}" "$1"
  rm -f "$XDG_CACHE_HOME/claude-acct/codex.json"
}

# codex_refused <file> <epoch> -- a run refused at the usage limit at that time, in the shape of the
# real one of 2026-11-08 16:18: a windowless record, then a task_complete whose error carries
# codex_error_info usage_limit_exceeded
codex_refused() {
  printf '{"timestamp":"%s","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"limit_id":"premium","limit_name":null,"primary":null,"secondary":null,"credits":{"has_credits":false,"unlimited":false,"balance":"0"},"individual_limit":null,"spend_control_reached":null,"plan_type":null,"rate_limit_reached_type":null}}}\n{"timestamp":"%s","type":"event_msg","payload":{"type":"task_complete","last_agent_message":null,"error":{"message":"You have hit your usage limit.","codex_error_info":"usage_limit_exceeded"},"started_at":%s,"completed_at":%s,"duration_ms":1673}}\n' \
    "$(date -u -d "@$2" +%FT%T.000Z)" "$(date -u -d "@$2" +%FT%T.000Z)" "$2" "$2" | codex_log "$1" "$2"
}

# rollout <week-used%> <5h-used%> <hours-until-week-reset>
rollout() {
  local reset=$((NOW + $3 * 3600)) short=$((NOW + 3600))
  printf '{"payload":{"type":"token_count","rate_limits":{"plan_type":"plus","primary":{"used_percent":%s,"window_minutes":300,"resets_at":%s},"secondary":{"used_percent":%s,"window_minutes":10080,"resets_at":%s},"rate_limit_reached_type":null}}}\n' \
    "$2" "$short" "$1" "$reset" | codex_log "$BATS_TEST_TMPDIR/codex/2026/11/rollout-a.jsonl"
}

# budget <file> <key|team> <spend> <max>
budget() {
  local obj='{"info":{"spend":%s,"max_budget":%s,"budget_reset_at":null,"team_id":"t1","models":["m1"]}}'
  [[ "$2" == team ]] && obj='{"team_info":{"spend":%s,"max_budget":%s,"budget_reset_at":null}}'
  # shellcheck disable=SC2059
  printf "$obj\n" "$3" "$4" > "$SANDBOX/gw/$1.json"
}

# refused <key> <message>: what the gateway answers that key's free budget probe
refused() { printf '{"error":{"message":"%s","type":"budget_exceeded"}}\n' "$2" > "$SANDBOX/gw/refused.$1"; }

# item <slug> <agent> <state> [tags] [model] [started epoch]
item() { jq -nc --arg s "$1" --arg a "$2" --arg st "$3" --arg t "${4:-}" --arg m "${5:-}" --arg at "$(date -u -d "@${6:-$NOW}" +%FT%TZ)" \
  '{slug: $s, agent: $a, state: $st, tags: $t, model: $m, started: $at}'; }

# queue_items <item json>... -- the queue holds exactly these items (from `item`): claude-acct reads it in process,
# so they are real item files. A done item is filed under the local day of $NOW.
queue_items() {
  local q="$HOME/.agent/queue" it slug state dir
  rm -rf "$q"
  for it in "$@"; do
    slug="$(jq -r .slug <<<"$it")" state="$(jq -r .state <<<"$it")"
    dir="$q/$state"
    [ "$state" != done ] || dir="$dir/$(date -d "@$NOW" +%F)"
    mkdir -p "$dir"
    jq -r '"slug: \(.slug)\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: \(.agent)\nqueued: \(.started)\nstarted: \(.started)",
      (if .tags != "" then "tags: \(.tags)" else empty end), (if .model != "" then "model: \(.model)" else empty end),
      "---\n\(.slug)"' <<<"$it" > "$dir/20261103-100000-$slug.md"
  done
}

# --- long-lived tokens (setup-token) ---------------------------------------------------
# rbw is a stub over $SANDBOX/vault: one file per entry, the password on line 1, the notes after a
# blank line. `rbw add|edit` runs $EDITOR on a temp file like the real one, and every call's argv
# lands in vault/argv.log, so a test can prove the token is never an argument.
TOK_MAIN=sk-ant-oat01-mainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmainmai   # setup tokens are 108 characters (TOKEN_LEN)

TOK_ALT=sk-ant-oat01-altaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltaltal

rbw_stub() {
  export SANDBOX
  mkdir -p "$SANDBOX/vault"
  cat > "$SANDBOX/bin/rbw" <<'STUB'
#!/usr/bin/env bash
V="$SANDBOX/vault"
echo "$*" >> "$V/argv.log"
case "$1" in
  unlocked) [[ ! -e "$V/locked" ]] ;;
  list) [[ ! -e "$V/locked" ]] && for f in "$V"/*; do [[ "${f##*/}" == @(argv.log|locked) ]] || printf '%s\t%s\n' "${f##*/}" "${f##*/}"; done ;;
  get)
    if [[ "$2" == --raw ]]; then
      [[ -f "$V/$3" ]] || exit 1
      jq -n --arg n "$(sed '1,2d' "$V/$3")" '{notes: $n}'
    else
      [[ -f "$V/$2" ]] || exit 1
      head -1 "$V/$2"
    fi ;;
  add|edit)
    t=$(mktemp); "${VISUAL:-$EDITOR}" "$t"; cp "$t" "$V/$2"; rm -f "$t" ;;
  *) exit 1 ;;
esac
STUB
  chmod +x "$SANDBOX/bin/rbw"
}

# vault_put <entry> <token> [notes]
vault_put() {
  mkdir -p "$SANDBOX/vault"
  printf '%s\n\n%s\n' "$2" "${3:-}" > "$SANDBOX/vault/$1"
}
