# shellcheck shell=bash
# agent-land lib/core.sh: Shared plumbing: usage, die and fail with the land_failed record, aq_retry, land_item_json, the clone it works from outside a checkout (land_clone, land_clone_reap), the superproject-only fetch (fetch_no_recurse), and the network-error retry (net_error, net_retry); the forge calls are in lib/forge.sh.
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

# fetch_no_recurse: every git fetch below reads the superproject only. A clone that registers a submodule it never
# populated (a sparse or blobless one) made `git fetch` die with "Could not access submodule" (ar-7889, hp-victus,
# unity-core-playground); the one place agent-land reads a submodule, pin_gate, fetches inside it itself. Appends to
# GIT_CONFIG_COUNT, as github_over_https does, so it is set once for every fetch instead of a flag on each.
fetch_no_recurse() {
  local n=${GIT_CONFIG_COUNT:-0} # mechanism: git's env-config index, appended to
  export "GIT_CONFIG_KEY_$n=fetch.recurseSubmodules" "GIT_CONFIG_VALUE_$n=false"
  export GIT_CONFIG_COUNT=$((n + 1))
}

# land_clone REPO PR WHY: run outside a checkout, agent-land works from its own clone of REPO, which a worker with
# none of the PR's repo has (ar-8499: ar-7889's lander on hp-victus built one by hand). GitHub only. Blobless and
# sparse (the top-level files plus the dirs in AGENT_LAND_CONE, which the gates read), so unity-core-playground costs
# its history and no large files; its submodules stay unpopulated and pin_gate reads the one a PR moves. One clone
# for each PR under AGENT_LAND_CLONES (default ~/.cache/agent-land/clones), reused by a re-run and removed by
# land_clone_reap once the PR lands. Then it enters the PR's own branch, so HEAD is the PR head (own_head). A merged
# PR whose branch is gone stays on the default branch: its merge proof needs no head. WHY is the refusal for a
# checkout that cannot be made.
land_clone() {
  local repo=$1 pr=$2 why=$3 out ref cone
  # shellcheck source=../../../lib/origin-repo.sh
  . "$LAND_BIN/../lib/origin-repo.sh"
  LAND_CLONE=${AGENT_LAND_CLONES:-${XDG_CACHE_HOME:-$HOME/.cache}/agent-land/clones}/${repo//\//--}-$pr
  cone=${AGENT_LAND_CONE:-.github .agent-land config docs scripts}
  if [ ! -e "$LAND_CLONE/.git" ]; then
    mkdir -p "${LAND_CLONE%/*}" || die "$why; and the clone dir ${LAND_CLONE%/*} cannot be made"
    out=$(host_creds git clone -q --filter=blob:none --sparse "https://github.com/$repo.git" "$LAND_CLONE" 2>&1) || {
      rm -rf "$LAND_CLONE"
      die "$why; and cloning $repo for it failed: $(lastline "$out")"
    }
    # shellcheck disable=SC2086  # one dir a word
    out=$(git -C "$LAND_CLONE" sparse-checkout set $cone 2>&1) || die "$why; and sparse-checkout in the clone failed: $(lastline "$out")"
  fi
  cd "$LAND_CLONE" || die "$why; and $LAND_CLONE cannot be entered"
  ref=$(gh pr view "$pr" -R "$repo" --json headRefName,isCrossRepository -q 'select(.isCrossRepository | not) | .headRefName' 2>/dev/null) || ref=''
  [ -n "$ref" ] || return 0
  if host_creds git fetch -q origin "+refs/heads/$ref:refs/remotes/origin/$ref" 2>/dev/null; then
    out=$(git checkout -q -B "$ref" --track "origin/$ref" 2>&1) || die "$why; and entering $ref in the clone failed: $(lastline "$out")"
  fi
  echo "clone: no checkout of $repo here; working from $LAND_CLONE on ${ref}"
}

# land_clone_reap: remove the clone land_clone made, once the PR is landed and recorded.
land_clone_reap() {
  [ -n "${LAND_CLONE:-}" ] || return 0
  cd "$HOME" && rm -rf "$LAND_CLONE"
}
