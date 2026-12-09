# shellcheck shell=bash
# agent-land lib/core.sh: Shared plumbing: usage, die and fail with the land_failed record, aq_retry, land_item_json, and the network-error retry (net_error, net_retry); the forge calls are in lib/forge.sh.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

usage() {
  sed -n '2,/^$/{s/^# \{0,1\}//;p}' "$0" >&2
  exit 2
}

die() {
  printf 'agent-land: %s\n' "$1" >&2
  exit 2
}

# land_failed STEP CAUSE: a landing that stopped goes on the record, where the pipeline line's done
# node reads it. A dry run lands nothing, and a wrong checkout or an unfinished PR body never began
# to land, like a refusal (die), and nor did a --outage gate refusal (outage), retried by design once an
# incident or a quiet time lets it pass; a red outage run is outage-run. Once merged only the bookkeeping failed, and the cause says so.
land_failed() {
  [ "${dry:-0}" = 1 ] && return 0
  case "$1" in repo | match | head | review | outage) return 0 ;; esac
  chain_event land land-failed "${project:-}" "${pr_ref:-#${pr:-}}" --item "${item:-}" --pr "${pr_ref:-}" --why "${merged:+merged, but }$1: $2"
}

fail() {
  local next=''
  [ -z "${pr_landed:-}" ] ||
    next="; #$pr is merged and only its record is left: re-run agent-land $pr${repo:+ --repo $repo}${item:+ --item $item} to finish it"
  printf 'agent-land: %s failed: %s%s\n' "$1" "$2" "$next" >&2
  land_failed "$1" "$2$next"
  exit 1
}

lastline() { printf '%s' "$1" | tail -n 1; }

# checkout_origin_owner DIR [gh|fj]: the owner in DIR's origin URL, or nothing (never a failure under pipefail). With gh
# or fj, only an origin on that forge counts (github.com is GitHub, any other host Forgejo): a checkout cloned from the
# other forge's mirror names an owner the forge asked has no PRs under.
checkout_origin_owner() {
  local url on_gh=0
  url=$(git -C "$1" config --get remote.origin.url 2>/dev/null) || return 0
  [[ "$url" != *github.com* ]] || on_gh=1
  case "${2:-}" in gh) [ "$on_gh" -eq 1 ] || return 0 ;; fj) [ "$on_gh" -eq 0 ] || return 0 ;; esac
  sed -nE 's#^.*[/:]([^/:]+)/[^/]+$#\1#p' <<<"$url"
}

aq_retry() {
  local n=1 rc err
  while :; do
    rc=0
    # AQ_PR_PROVEN: own_item proved the PR is the item's before any pr= this writes (agent-queue check_pr_claim).
    { err=$(AQ_PR_PROVEN=1 agent-queue "$@" 2>&1 1>&3 3>&-) || rc=$?; } 3>&1
    [ "$rc" -eq "$QUEUE_BUSY" ] && [ "$n" -lt "$QUEUE_TRIES" ] || break
    n=$((n + 1))
  done
  [ -z "$err" ] || printf '%s\n' "$err" >&2
  return "$rc"
}

# land_item_json -> $item's JSON from agent-queue show on stdout; its stderr is read apart and passed
# on to ours, so a warning it prints (a plan phase line that moved) never lands in the JSON jq reads.
land_item_json() {
  local err rc=0
  { err=$(aq_retry show "$item" --json 2>&1 1>&3 3>&-) || rc=$?; } 3>&1
  [ "$rc" -eq 0 ] || fail item "agent-queue show: $(lastline "$err")"
  [ -z "$err" ] || printf '%s\n' "$err" >&2
}

net_error() {
  case "$(lastline "$1")" in
  *'connection reset by peer'* | *'Connection reset by peer'* | *'connection refused'* | *'Connection refused'* | \
    *'i/o timeout'* | *'TLS handshake timeout'* | *'context deadline exceeded'* | *'unexpected EOF'* | \
    *'HTTP 500'* | *'HTTP 502'* | *'HTTP 503'* | *'HTTP 504'* | *'the proxy in front of Forgejo refused'*) return 0 ;;
  esac
  return 1
}

net_retry() {
  ((++net <= CHECKS_NET_TRIES)) || fail checks "lost the connection to the API $net times: $(lastline "$1")"
  echo "checks: lost the connection to the API ($net of $CHECKS_NET_TRIES retries), reading again"
  sleep "$CHECKS_POLL"
}
