#!/usr/bin/env bash
# mem0.sh - the one mem0 client: config, key reader and calls. As a program it is `mem0` on PATH, which
# `kblab memory search|show|add|set|drop` runs (mem0_usage), and agent-ask and agent-propose too.
# agentctl-dream and agentctl-nightly-sync source it for the config and the key.
#
# The endpoint, user and secret path stay out of this public repo. They live in
# ~/.config/agentctl/mem0.env (stowed from the private overlay):
#   MEM0_BASE_URL=https://mem0.your.lan
#   MEM0_USER_ID=you
#   MEM0_SECRET=$HOME/path/to/client-credentials.secret.yaml   the sops file holding MEM0_API_KEY (and the
#     Cloudflare Access pair CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET for the public host)
#
# The key is never stored in the env file: mem0_key decrypts it at the moment of use, unless MEM0_API_KEY
# is already in the environment (a model process the nightly sync started holds it, and no sops): the
# exported value wins, name by name, and a process that exports the key and the Access pair never runs sops.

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

# mem0_cred <NAME>: print one credential (MEM0_API_KEY, CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET): the
# exported value when there is one, so a process that holds them all never runs sops; else the sops file.
mem0_cred() {
  if [ -n "${!1:-}" ]; then printf '%s\n' "${!1}"; else mem0_secret_field "$1"; fi
}

# mem0_key: print the m0sk_ client key, from the environment or the sops file MEM0_SECRET names (run
# mem0_load first). The message names the source. Only a key that looks like one is printed, so a partial
# read cannot pass as a credential and bring back a silent 401.
mem0_key() {
  local key src="${MEM0_API_KEY:+the exported MEM0_API_KEY}"
  [ -n "$src" ] || src="${MEM0_SECRET:-}"
  [ -n "$src" ] || { echo "no mem0 key: MEM0_API_KEY and MEM0_SECRET are unset (run mem0_load)" >&2; return 1; }
  key="$(mem0_cred MEM0_API_KEY)"
  case "$key" in
    m0sk_*) printf '%s\n' "$key" ;;
    *) echo "no mem0 key could be read from $src" >&2; return 1 ;;
  esac
}

# mem0_curl_auth: print the curl config (-K -) for every mem0 call: the X-API-Key header, plus the
# Cloudflare Access service-token pair (CF_ACCESS_CLIENT_ID, CF_ACCESS_CLIENT_SECRET) when the environment or
# the sops file holds both. The public host sits behind Access and needs the pair; the LAN host never meets Access,
# and the extra headers are ignored there. Pipe it to curl's stdin so no argv holds a secret.
mem0_curl_auth() {
  local key id sec
  key="$(mem0_key)" || return 1
  printf 'header = "X-API-Key: %s"\n' "$key"
  id="$(mem0_cred CF_ACCESS_CLIENT_ID)" sec="$(mem0_cred CF_ACCESS_CLIENT_SECRET)"
  [ -n "$id" ] && [ -n "$sec" ] || return 0
  printf 'header = "CF-Access-Client-Id: %s"\nheader = "CF-Access-Client-Secret: %s"\n' "$id" "$sec"
}

# mem0_call <method> <path> [json]: one call; prints the response body (run mem0_load first). A read (a
# GET, or POST /search) that gets a 429 or 5xx is tried again, up to MEM0_TRIES (3) in all, after its
# Retry-After seconds or 1, 2, 4..., each wait capped at 5 s. A write is sent once: a lost answer does not
# say whether it was stored. A read gets MEM0_TIMEOUT (8) seconds, a write 30, as storing embeds the text.
mem0_call() {
  local method="$1" path="$2" json="${3:-}" auth out code wait try=1 tries=1 secs=30
  auth="$(mem0_curl_auth)" || return 1
  case "$method $path" in "GET "* | "POST /search") tries="${MEM0_TRIES:-3}" secs="${MEM0_TIMEOUT:-8}" ;; esac
  # The status and Retry-After come back as one last line, after the body.
  local args=(-sS -K - --max-time "$secs" -w '\n%{http_code} %header{retry-after}' -X "$method")
  [ -z "$json" ] || args+=(-H 'Content-Type: application/json' --data-binary "$json")
  while :; do
    out="$(printf '%s\n' "$auth" | curl "${args[@]}" "$MEM0_BASE_URL$path" 2>/dev/null)"
    read -r code wait <<<"${out##*$'\n'}"
    case "$code" in
      2??) printf '%s\n' "${out%$'\n'*}"; return 0 ;;
      429 | 5??)
        [ "$try" -lt "$tries" ] || break
        [[ "$wait" =~ ^[0-9]+$ ]] || wait=$((1 << (try - 1)))
        [ "$wait" -le 5 ] || wait=5
        sleep "$wait"; try=$((try + 1)) ;;
      *) break ;;
    esac
  done
  echo "mem0 $method ${path%%\?*} failed (HTTP ${code:-none})" >&2
  return 1
}

# mem0_by_id <method> <id> [json]: a call on one memory. The id has to look like one: an empty id would
# turn a DELETE of one memory into a call on all of them.
mem0_by_id() {
  [[ "$2" =~ ^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$ ]] ||
    { echo "'$2' is no memory id: \`search\` prints them" >&2; return 1; }
  mem0_call "$1" "/memories/$2" "${3:-}"
}

# mem0_get <id>: one memory as JSON. The server answers an id it does not hold with 200 and `null`.
mem0_get() {
  local row
  row="$(mem0_by_id GET "$1")" || return 1
  jq -e 'type == "object"' <<<"$row" >/dev/null 2>&1 || { echo "no memory $1" >&2; return 1; }
  printf '%s\n' "$row"
}

# mem0_add <fact>: store it as written and print its id. `infer` is false because the server's extractor
# drops a dense fact and still answers 200, with no results.
mem0_add() {
  local body out ids
  body="$(jq -cn --arg c "$1" --arg u "$MEM0_USER_ID" \
    '{messages: [{role: "user", content: $c}], user_id: $u, infer: false}')" || return 1
  out="$(mem0_call POST /memories "$body")" || return 1
  ids="$(jq -r '[.results[]? | select(.event == "ADD") | .id] | join(" ")' <<<"$out" 2>/dev/null)"
  [ -n "$ids" ] || { echo "mem0 stored nothing: $out" >&2; return 1; }
  printf '%s\n' "$ids"
}

# mem0_text [json flag]: rows on stdin as they are, or one `id<TAB>text` line each, the score
# between the two when a row has one.
mem0_text() {
  if [ -n "${1:-}" ]; then cat; else jq -r '(if type == "array" then .[] else . end) | [.id, (.score // empty | . * 100 | round / 100 | tostring), (.memory | gsub("\\s+"; " "))] | join("\t")'; fi
}

mem0_usage() {
  cat >&2 <<'EOF'
usage: mem0 search [-n N] [--json] <words>   the closest memories, best first: id<TAB>score<TAB>text (5 unless -n)
       mem0 show [--json] <id>               one memory
       mem0 add <fact>                       store a fact as written, print its id
       mem0 set <id> <fact>                  replace a memory's text
       mem0 drop <id>                        delete a memory, printing it first
There is no list: the server returns only its 20 oldest rows.
EOF
  exit 2
}

mem0_main() {
  local verb="${1:-}" n=5 json="" words=() body out
  shift || mem0_usage
  while [ $# -gt 0 ]; do
    case "$1" in
      -n) [ "$verb" = search ] && [[ "${2:-}" =~ ^[1-9][0-9]*$ ]] || mem0_usage; n="$2"; shift 2 ;;
      --json) case "$verb" in search | show) json=1; shift ;; *) mem0_usage ;; esac ;;
      --) shift; words+=("$@"); break ;;
      -*) mem0_usage ;;
      *) words+=("$1"); shift
        # A fact is text from its first word on, so an option inside it is stored, not obeyed.
        case "$verb ${#words[@]}" in "add 1" | "set 2") words+=("$@"); break ;; esac ;;
    esac
  done
  [[ "${words[*]}" == *[![:space:]]* ]] || mem0_usage
  case "$verb" in search | add) ;; show | drop) [ "${#words[@]}" -eq 1 ] || mem0_usage ;; set) [[ "${words[*]:1}" == *[![:space:]]* ]] || mem0_usage ;; *) mem0_usage ;; esac
  mem0_load || return 1
  case "$verb" in
    search)
      # bounded: a number the option check above passed
      body="$(jq -cn --arg q "${words[*]}" --arg u "$MEM0_USER_ID" --argjson n "$n" '{query: $q, filters: {user_id: $u}, top_k: $n}')" || return 1
      out="$(mem0_call POST /search "$body")" || return 1
      jq -c '.results // []' <<<"$out" | mem0_text "$json" ;;
    show) out="$(mem0_get "${words[0]}")" || return 1; mem0_text "$json" <<<"$out" ;;
    add) mem0_add "${words[*]}" ;;
    set)
      mem0_get "${words[0]}" >/dev/null || return 1
      body="$(jq -cn --arg t "${words[*]:1}" '{text: $t}')" || return 1
      mem0_by_id PUT "${words[0]}" "$body" >/dev/null || return 1
      out="$(mem0_get "${words[0]}")" || return 1; mem0_text <<<"$out" ;;
    drop)
      out="$(mem0_get "${words[0]}")" || return 1
      mem0_by_id DELETE "${words[0]}" >/dev/null || return 1
      mem0_text <<<"$out" ;;
  esac
}

# Run as a program, not sourced.
if [ "${BASH_SOURCE[0]:-}" = "$0" ]; then
  set -o pipefail
  mem0_main "$@"
fi
# Rust or bash: Rust, a sourced glue lib no longer kept as bash; it waits only on callers the open port PRs edit | carried by: outbox bash-to-3000-libs-rest | system: notes
