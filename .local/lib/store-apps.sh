# shellcheck shell=bash
# store-apps.sh - the store apps of every product, from project-map.json, and the read client the
# store tools (store-sales, store-reviews, sentry-issues) fetch with.
#
#   . store-apps.sh
#   store_apps                     one {project, store, app} per line, each app once per product
#   store_creds <creds args>       CREDS, from `release-state creds` (stores.rs, the one home of the
#                                  store credentials); cred <jq path> and cred_why <store> read it
#   store_fetch <url> <token> <out> [query-body-file]
#                                  the HTTP status of a read, its body in <out>, 429 and 5xx retried
#   store_api_error <file>         the error text Apple or Google answered with, else empty
#   uri_enc <text>                 the text percent-encoded for one URL query value or path segment
#   JQ_EPOCH                       a jq `epoch` def: an ISO time with its offset, to epoch seconds
#   tool_mode [arg]                MODE of a tool whose one argument is [--json] or publish: json, or
#                                  publish; help is the tool's `usage 0`, anything else its `usage`
#   tool_scratch                   TMP, a scratch dir the EXIT trap removes
#   tool_publish <f.prom> <cmd>    the gauges cmd prints with $GAUGE_JQ as this machine's textfile; a
#                                  failure is said on stderr and leaves the last good file
#
# A credential or token reaches curl only on stdin and the caller only on a pipe: never argv,
# never a file on disk. The caller sets PROBE_TIMEOUT (seconds, the guard on every external call;
# default 20).
#
# Each product's store targets (`trackers.<p>.targets[].live`: steam.app, play.package,
# testflight.app), the list release-state probes. store-reviews and store-sales read their
# stores for exactly these apps. A product not visible on this machine's profile is left out.

uri_enc() { jq -rn --arg s "$1" '$s|@uri'; }

# JQ_EPOCH: a jq def, an ISO time with its offset (Z, +HH:MM, or +HHMM; fractional seconds too)
# to epoch seconds. A time with no offset reads as UTC; null when its first 19 characters are not a date and
# time. jq's own date parsers ignore the offset. The `iso-time` row in .config/fact-owners/owners.json fails a hand-built
# offset sum anywhere else.
# shellcheck disable=SC2034 # read by the scripts that source this file
JQ_EPOCH='def epoch: if . == null or . == "" then null else
    (.[0:19] + "Z" | fromdateiso8601? // null) as $u | if $u == null then null else
    $u - ((.[19:] | capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")
           | (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60)) // 0) end end;'

store_apps() {
  local map
  map="$(agent-core project map-file)"
  [ -f "$map" ] || { echo "no registry at $map" >&2; return 1; }
  jq -c --slurpfile keys <(agent-core project keys | jq -R .) '
    [(.trackers // {}) | to_entries[]
     | select(.value | type == "object") | .key as $p | select($keys | index($p))
     | (.value.targets // [])[] | objects | .live // {}
     | ({project: $p, store: "steam", app: .steam.app},
        {project: $p, store: "play", app: .play.package},
        {project: $p, store: "app_store", app: .testflight.app})
     | select(.app != null) | .app |= tostring] | unique[]' "$map"
}
# The store APIs the tools read.
PLAY_API=https://androidpublisher.googleapis.com/androidpublisher/v3
AGENT_CORE="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../bin/agent-core"
# gauge($name; $help; series): one gauge for `agent-core prom publish`, series its [labels, value] pairs.
GAUGE_JQ='def gauge($name; $help; series): {name: $name, help: $help, series: [series]};'

ASC_API=https://api.appstoreconnect.apple.com/v1

CREDS=""

declare -F now_epoch >/dev/null || now_epoch() { date +%s; }

# store_creds <release-state creds args>: run once in the caller's main shell, before its readers
# fork. A failed call is every store's why, naming the cause: these tools need the fleet build that
# has the creds verb (exit 2 is a binary older than it).
store_creds() {
  local bin rc=0
  bin="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../bin/release-state"
  [ -x "$bin" ] || { CREDS='{"why":"release-state is not built (fleet crate)"}'; return; }
  CREDS="$("$bin" creds "$@" 2>/dev/null)" || rc=$?
  case "$rc" in
    0) ;;
    2) CREDS='{"why":"release-state has no creds verb: rebuild the fleet crate"}' ;;
    *) CREDS="{\"why\":\"release-state creds failed (exit $rc)\"}" ;;
  esac
}
# cred <jq path> -> that field of CREDS, else empty; on a pipe, since a here-string can land in a
# temp file.
cred() { printf '%s' "$CREDS" | jq -r "$1 // empty" 2>/dev/null; }
# cred_why <store> -> why that store has no credential, else empty.
cred_why() { printf '%s' "$CREDS" | jq -r --arg k "$1" '.[$k].why // .why // empty' 2>/dev/null; }

# Retries of a GET the store answered 429 or 5xx, each after its Retry-After (seconds), else
# STORE_RETRY_BASE doubling, never longer than STORE_RETRY_MAX.
STORE_RETRIES=2
STORE_RETRY_BASE="${STORE_RETRY_BASE:-2}" # mechanism: retry backoff
STORE_RETRY_MAX=30 # limit(load): the longest wait a Retry-After may ask, so one slow store cannot hold a run

# store_fetch <url> <bearer-token> <out-file> [query-body-file] -> the HTTP status on stdout, the
# body (an error's too) in out-file. An empty token sends no Authorization header (Steam's key
# rides in the URL, which reaches curl on stdin too). Only for reads, since a 429 or 5xx is
# retried: a GET, or with a query body file a POST that only queries (Search Console's
# searchAnalytics), never a write. Exit 1 when curl could not get an answer at all. With
# STORE_KEEP_HEADERS=1 the response headers stay in <out-file>.h.
store_fetch() {
  local try=0 code wait t="${PROBE_TIMEOUT:-20}" # mechanism: a guard on each external call
  while :; do
    code="$({ printf 'url = "%s"\n' "$1"; [ -z "$2" ] || printf 'header = "Authorization: Bearer %s"\n' "$2"
      [ -z "${4:-}" ] || printf 'header = "Content-Type: application/json"\ndata-binary = "@%s"\n' "$4"
      printf 'output = "%s"\ndump-header = "%s.h"\nwrite-out = "%%{http_code}"\n' "$3" "$3"; } \
      | timeout "$t" curl -sS -g --max-time "$t" -K - 2>/dev/null)" || { rm -f "$3.h"; return 1; }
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

tool_mode() {
  MODE=json
  case "${1:-}" in
    ""|--json) ;;
    publish) MODE=publish ;;
    -h|--help|help) usage 0 ;;
    *) usage ;;
  esac
}
tool_scratch() {
  TMP="$(mktemp -d)" || die "cannot make a scratch dir"
  trap 'rm -rf "$TMP"' EXIT
}
tool_publish() {
  local name="$1" gauges
  shift
  gauges="$("$@")" || { echo "could not build $name" >&2; return 1; }
  "$AGENT_CORE" prom publish "$name" <<<"$gauges"
}
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
