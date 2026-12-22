# shellcheck shell=bash
# mem0.sh - the one mem0 client config, key reader and search. Sourced by .ai-rc, agent-propose,
# agentctl-dream, agentctl-nightly-sync; run as a program (`bash mem0.sh search <query> [top_k]`, which
# loads the config first) by agent-ask; the remember commands and the mem0-ops skill point at it.
#
# The endpoint, user and secret path stay out of this public repo. They live in
# ~/.config/agentctl/mem0.env (stowed from the private overlay):
#   MEM0_BASE_URL=https://mem0.your.lan
#   MEM0_USER_ID=you
#   MEM0_SECRET=$HOME/path/to/client-credentials.secret.yaml   the sops file holding MEM0_API_KEY (and the
#     Cloudflare Access pair CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET for the public host)
#
# The key is never stored in the env file: mem0_key decrypts it at the moment of use.

# mem0_load [env file]: source the env file and export the three names. Fails with the reason.
mem0_load() {
  local f="${1:-${MEM0_ENV:-$HOME/.config/agentctl/mem0.env}}"
  [ -r "$f" ] || { echo "no mem0 config at $f" >&2; return 1; }
  # shellcheck source=/dev/null
  . "$f"
  [ -n "${MEM0_BASE_URL:-}" ] && [ -n "${MEM0_USER_ID:-}" ] && [ -n "${MEM0_SECRET:-}" ] ||
    { echo "$f needs MEM0_BASE_URL, MEM0_USER_ID and MEM0_SECRET" >&2; return 1; }
  export MEM0_BASE_URL MEM0_USER_ID MEM0_SECRET
}

# mem0_secret_field <NAME>: print one value of the sops file MEM0_SECRET names, or nothing (run mem0_load
# first). sops stays quiet: a missing age key and a wrong path both read as an empty value.
mem0_secret_field() {
  [ -n "${MEM0_SECRET:-}" ] || return 0
  sops -d "$MEM0_SECRET" 2>/dev/null | awk -v k="$1:" '$1 == k {print $2}' | tr -d '"'
}

# mem0_key: print the m0sk_ client key from the sops file MEM0_SECRET names (run mem0_load first). The
# message names the file. Only a key that looks like one is printed, so a partial read cannot pass as a
# credential and bring back a silent 401.
mem0_key() {
  local key
  [ -n "${MEM0_SECRET:-}" ] || { echo "no mem0 key: MEM0_SECRET is unset (run mem0_load)" >&2; return 1; }
  key="$(mem0_secret_field MEM0_API_KEY)"
  case "$key" in
    m0sk_*) printf '%s\n' "$key" ;;
    *) echo "no mem0 key could be read from $MEM0_SECRET" >&2; return 1 ;;
  esac
}

# mem0_curl_auth: print the curl config (-K -) for every mem0 call: the X-API-Key header, plus the
# Cloudflare Access service-token pair (CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET) when the sops file
# holds both. The public host sits behind Access and needs the pair; the LAN host never meets Access,
# and the extra headers are ignored there. Pipe it to curl's stdin so no argv holds a secret.
mem0_curl_auth() {
  local key id sec
  key="$(mem0_key)" || return 1
  printf 'header = "X-API-Key: %s"\n' "$key"
  id="$(mem0_secret_field CF_ACCESS_CLIENT_ID)" sec="$(mem0_secret_field CF_ACCESS_CLIENT_SECRET)"
  [ -n "$id" ] && [ -n "$sec" ] || return 0
  printf 'header = "CF-Access-Client-Id: %s"\nheader = "CF-Access-Client-Secret: %s"\n' "$id" "$sec"
}

# mem0_search <query> [top_k]: the text of each memory POST /search returns for MEM0_USER_ID, one per
# line, best first (run mem0_load first). The scope goes in `filters` and the rows sit at
# `.results[]` (mem0-ops traps 2 and 3). A search is a read, so a 429 or 5xx is tried again, up to
# MEM0_TRIES (3) in all, after its Retry-After seconds or 1, 2, 4..., each wait capped at 5 s, and
# each call at MEM0_TIMEOUT (8) seconds. The credentials go to curl on stdin (mem0_curl_auth), never in its argv.
mem0_search() {
  local q="$1" k="${2:-5}" auth body tmp code try=1 wait
  auth="$(mem0_curl_auth)" || return 1
  # bounded: a number, flag or timestamp
  body="$(jq -cn --arg q "$q" --arg u "$MEM0_USER_ID" --argjson k "$k" '{query: $q, filters: {user_id: $u}, top_k: $k}')" || return 1
  tmp="$(mktemp -d)" || return 1
  while :; do
    code="$(printf '%s\n' "$auth" |
      curl -sS -K - --max-time "${MEM0_TIMEOUT:-8}" -o "$tmp/body" -D "$tmp/headers" -w '%{http_code}' \
        -X POST -H 'Content-Type: application/json' --data "$body" "$MEM0_BASE_URL/search" 2>/dev/null)"
    case "$code" in
      2??) jq -r '.results[]?.memory // empty' "$tmp/body" 2>/dev/null; rm -rf -- "$tmp"; return 0 ;;
      429|5??)
        [ "$try" -lt "${MEM0_TRIES:-3}" ] || break
        wait="$(tr -d '\r' <"$tmp/headers" | awk 'tolower($1) == "retry-after:" { print $2 }' | tail -n1)"
        [[ "$wait" =~ ^[0-9]+$ ]] || wait=$((1 << (try - 1)))
        [ "$wait" -le 5 ] || wait=5
        sleep "$wait"; try=$((try + 1)) ;;
      *) break ;;
    esac
  done
  echo "mem0 search failed (HTTP ${code:-none})" >&2
  rm -rf -- "$tmp"; return 1
}

# Run as a program, not sourced.
if [ "${BASH_SOURCE[0]:-}" = "$0" ]; then
  case "${1:-}:$#" in
    search:2 | search:3) mem0_load && mem0_search "${@:2}" ;;
    *) echo "usage: mem0.sh search <query> [top_k]" >&2; exit 2 ;;
  esac
fi
