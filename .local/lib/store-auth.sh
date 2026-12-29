# shellcheck shell=bash
# store-auth.sh - read-only store credentials from rbw, and the signed tokens the store APIs take.
# Sourced by release-state, store-sales, store-reviews and sentry-issues. A credential
# or token only ever reaches curl on stdin and openssl through a process substitution: never argv,
# never a file on disk.
#
#   store_google_token <rbw entry> <scope>  -> STORE_TOKEN, or STORE_WHY (a service-account JSON)
#   store_asc_jwt <rbw entry>               -> STORE_TOKEN, or STORE_WHY ({key_id, issuer_id, p8})
#   Both leave the entry in STORE_RAW, so a caller reads its other fields without a second get.
#   store_rbw_ready                         -> 0, or 1 with STORE_WHY (missing, locked)
#   store_tokens [play <entry> <scope>] [asc <entry>]
#                                           -> PLAY_TOKEN and PLAY_RAW, else PLAY_WHY; ASC_TOKEN and
#                                              ASC_RAW, else ASC_WHY; for the stores named, each RAW the
#                                              entry without its key. 1 with STORE_WHY, each named
#                                              store's why too, when rbw is not ready
#   store_api_error <file>                  -> the error text Apple or Google answered with, else empty
#
# The caller sets PROBE_TIMEOUT (seconds, the guard on every external call; default 20).

# The store APIs the tools read, and the scope a Play token asks for to read the first.
PLAY_API=https://androidpublisher.googleapis.com/androidpublisher/v3
PLAY_SCOPE=https://www.googleapis.com/auth/androidpublisher
ASC_API=https://api.appstoreconnect.apple.com/v1
# The read-only app keys: release-state probes with them, and store-reviews reads reviews with them
# (reviews are app information, not sales; store-sales keeps its own sales keys). One rbw entry per
# store, never the release keys the upload workflows use. Formats: docs/operations/release-state.md,
# "Store credentials".
RBW_APP_PLAY=release_state_play
RBW_APP_ASC=release_state_asc

STORE_TOKEN="" STORE_WHY="" STORE_RAW=""
PLAY_TOKEN="" PLAY_WHY="" PLAY_RAW="" ASC_TOKEN="" ASC_WHY="" ASC_RAW=""

declare -F now_epoch >/dev/null || now_epoch() { date +%s; }

secret_curl() { timeout "${PROBE_TIMEOUT:-20}" curl -fsS -g --max-time "${PROBE_TIMEOUT:-20}" -K - 2>/dev/null; }

# store_get <url> [bearer-token]
store_get() {
  { printf 'url = "%s"\n' "$1"; [ -z "${2:-}" ] || printf 'header = "Authorization: Bearer %s"\n' "$2"; } | secret_curl
}

# Retries of a GET the store answered 429 or 5xx, each after its Retry-After (seconds), else
# STORE_RETRY_BASE doubling, never longer than STORE_RETRY_MAX.
STORE_RETRIES=2
STORE_RETRY_BASE="${STORE_RETRY_BASE:-2}" # mechanism: retry backoff
STORE_RETRY_MAX=30

# store_fetch <url> <bearer-token> <out-file> [query-body-file] -> the HTTP status on stdout, the
# body (an error's too) in out-file. An empty token sends no Authorization header (Steam's key
# rides in the URL, which reaches curl on stdin too). Only for reads, since a 429 or 5xx is
# retried: a GET, or with a query body file a POST that only queries (Search Console's
# searchAnalytics), never a write. Exit 1 when curl could not get an answer at all. With
# STORE_KEEP_HEADERS=1 the response headers stay in <out-file>.h.
store_fetch() {
  local try=0 code wait
  while :; do
    code="$({ printf 'url = "%s"\n' "$1"; [ -z "$2" ] || printf 'header = "Authorization: Bearer %s"\n' "$2"
      [ -z "${4:-}" ] || printf 'header = "Content-Type: application/json"\ndata-binary = "@%s"\n' "$4"
      printf 'output = "%s"\ndump-header = "%s.h"\nwrite-out = "%%{http_code}"\n' "$3" "$3"; } \
      | timeout "${PROBE_TIMEOUT:-20}" curl -sS -g --max-time "${PROBE_TIMEOUT:-20}" -K - 2>/dev/null)" || { rm -f "$3.h"; return 1; }
    if [[ ! "$code" =~ ^(429|5[0-9][0-9])$ ]] || [ "$try" -ge "$STORE_RETRIES" ]; then
      [ -n "${STORE_KEEP_HEADERS:-}" ] || rm -f "$3.h"
      printf '%s' "$code"; return 0
    fi
    wait="$(sed -n 's/^[Rr]etry-[Aa]fter: *\([0-9][0-9]*\).*/\1/p' "$3.h" 2>/dev/null | tail -n 1)"
    try=$((try + 1))
    wait="${wait:-$((STORE_RETRY_BASE << (try - 1)))}"
    [ "$wait" -le "$STORE_RETRY_MAX" ] || wait="$STORE_RETRY_MAX"
    sleep "$wait"
  done
}

# store_api_error <file> -> Apple's or Google's error text in a store answer, else empty.
store_api_error() { jq -r '[.errors[]?.detail, .error.message?] | map(select(. != null)) | first // empty' "$1" 2>/dev/null; }

b64url() { basenc --base64url -w0 | tr -d '='; }

# openssl signs ECDSA as DER; JOSE wants R and S as two fixed 32-byte integers. RS256 passes through.
jose_sig() {
  [ "$1" = ES256 ] || { cat; return; }
  openssl asn1parse -inform DER 2>/dev/null \
    | awk '/INTEGER/ { h = $0; sub(/.*:/, "", h); h = sprintf("%64s", h); gsub(/ /, "0", h); printf "%s", substr(h, length(h) - 63) }' \
    | xxd -r -p
}

# jwt <RS256|ES256> <header-json> <claims-json> <pem> -> a signed JWT, or nothing.
jwt() {
  local alg="$1" pem="$4" input sig
  input="$(printf '%s' "$2" | b64url).$(printf '%s' "$3" | b64url)"
  sig="$(printf '%s' "$input" | openssl dgst -sha256 -sign <(printf '%s' "$pem") -binary 2>/dev/null | jose_sig "$alg" | b64url)"
  [ -n "$sig" ] && printf '%s.%s' "$input" "$sig"
}

rbw_read() { timeout "${PROBE_TIMEOUT:-20}" rbw get "$1" </dev/null 2>/dev/null; }

# secret_field <json> <key>: on a pipe, because a here-string can land in a temp file.
secret_field() { printf '%s' "$1" | jq -r --arg k "$2" '.[$k] // empty' 2>/dev/null; }

# `rbw unlocked` first: a bare `rbw get` on a locked vault raises pinentry on the desktop, and a
# runner would do that on every pass. The vault is never unlocked here.
store_rbw_ready() {
  STORE_WHY=""
  command -v rbw >/dev/null 2>&1 || { STORE_WHY="rbw is not installed"; return 1; }
  timeout "${PROBE_TIMEOUT:-20}" rbw unlocked </dev/null >/dev/null 2>&1 || { STORE_WHY="rbw is locked"; return 1; }
}

store_google_token() {
  local entry="$1" scope="$2" raw email pem now claims assertion answer
  STORE_TOKEN="" STORE_WHY=""
  raw="$(rbw_read "$entry")" && [ -n "$raw" ] || { STORE_WHY="no rbw entry $entry"; return 1; }
  STORE_RAW="$raw"
  email="$(secret_field "$raw" client_email)"
  pem="$(secret_field "$raw" private_key)"
  [ -n "$email" ] && [ -n "$pem" ] || { STORE_WHY="rbw entry $entry is not a service account"; return 1; }
  now="$(now_epoch)"
  # bounded: a number, flag or timestamp
  claims="$(jq -nc --arg iss "$email" --arg scope "$scope" --argjson now "$now" \
    '{iss: $iss, scope: $scope, aud: "https://oauth2.googleapis.com/token", iat: $now, exp: ($now + 600)}')"
  assertion="$(jwt RS256 '{"alg":"RS256","typ":"JWT"}' "$claims" "$pem")"
  [ -n "$assertion" ] || { STORE_WHY="cannot sign with rbw entry $entry"; return 1; }
  answer="$(printf 'url = "https://oauth2.googleapis.com/token"\ndata = "grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer&assertion=%s"\n' "$assertion" | secret_curl)" \
    || { STORE_WHY="google token request failed"; return 1; }
  STORE_TOKEN="$(printf '%s' "$answer" | jq -r '.access_token // empty' 2>/dev/null)"
  [ -n "$STORE_TOKEN" ] || { STORE_WHY="google token answer has no token"; return 1; }
}

store_asc_jwt() {
  local entry="$1" raw kid iss pem now
  STORE_TOKEN="" STORE_WHY=""
  raw="$(rbw_read "$entry")" && [ -n "$raw" ] || { STORE_WHY="no rbw entry $entry"; return 1; }
  STORE_RAW="$raw"
  kid="$(secret_field "$raw" key_id)"
  iss="$(secret_field "$raw" issuer_id)"
  pem="$(secret_field "$raw" p8 | base64 -d 2>/dev/null)"
  [ -n "$kid" ] && [ -n "$iss" ] && [ -n "$pem" ] || { STORE_WHY="rbw entry $entry needs key_id, issuer_id and p8"; return 1; }
  now="$(now_epoch)"
  # bounded: a number, flag or timestamp
  STORE_TOKEN="$(jwt ES256 "$(jq -nc --arg k "$kid" '{alg: "ES256", kid: $k, typ: "JWT"}')" \
    "$(jq -nc --arg i "$iss" --argjson now "$now" '{iss: $i, iat: $now, exp: ($now + 900), aud: "appstoreconnect-v1"}')" "$pem")"
  [ -n "$STORE_TOKEN" ] || { STORE_WHY="cannot sign with rbw entry $entry"; return 1; }
}

# keyless <entry json> <key field> -> the entry without its key, for the fields a caller reads.
keyless() { printf '%s' "$1" | jq -c --arg k "$2" 'del(.[$k])' 2>/dev/null; }

# One token per store, made once in the caller's main shell, before its readers fork; a bad entry
# is that store's why, and the other store still reads. PLAY_RAW and ASC_RAW hold no key, and
# STORE_RAW is emptied, so no private key outlives the signing.
store_tokens() {
  local play="" scope="" asc=""
  PLAY_TOKEN="" PLAY_WHY="" PLAY_RAW="" ASC_TOKEN="" ASC_WHY="" ASC_RAW=""
  while [ $# -gt 0 ]; do
    case "$1:$#" in
      play:[3-9]*) play="$2" scope="$3"; shift 3 ;;
      asc:[2-9]*) asc="$2"; shift 2 ;;
      *) echo "store_tokens: bad arguments at '$1'" >&2; return 2 ;;
    esac
  done
  if ! store_rbw_ready; then
    [ -z "$play" ] || PLAY_WHY="$STORE_WHY"
    [ -z "$asc" ] || ASC_WHY="$STORE_WHY"
    return 1
  fi
  if [ -n "$play" ]; then
    if store_google_token "$play" "$scope"; then PLAY_TOKEN="$STORE_TOKEN" PLAY_RAW="$(keyless "$STORE_RAW" private_key)"; else PLAY_WHY="$STORE_WHY"; fi
  fi
  if [ -n "$asc" ]; then
    if store_asc_jwt "$asc"; then ASC_TOKEN="$STORE_TOKEN" ASC_RAW="$(keyless "$STORE_RAW" p8)"; else ASC_WHY="$STORE_WHY"; fi
  fi
  STORE_RAW=""
  return 0
}
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
