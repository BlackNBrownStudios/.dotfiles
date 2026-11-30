# shellcheck shell=bash
# agent-land lib/core.sh: Shared plumbing: usage, die and fail with the land_failed record, aq_retry, the gh and Forgejo wrappers (gh, gh_read, fj_detect, fj_send) with network retry, and the PR reads and writes (pr_view, pr_edit_body, pr_merge, pr_files).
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
# to land, like a refusal (die). Once merged only the bookkeeping failed, and the cause says so.
land_failed() {
  [ "${dry:-0}" = 1 ] && return 0
  case "$1" in repo | match | head | review) return 0 ;; esac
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
    { err=$(agent-queue "$@" 2>&1 1>&3 3>&-) || rc=$?; } 3>&1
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

gh_read() {
  local var=$1 errf rc=0 got
  shift
  errf=$(mktemp) || fail checks "mktemp: no scratch for a gh read"
  got=$(gh "$@" 2>"$errf") || rc=$?
  gh_err=$(<"$errf")
  rm -f "$errf"
  printf -v "$var" '%s' "$got"
  return "$rc"
}

# gh: gh with its stderr held back unless it fails. The steps capture 2>&1 so a failure's last line
# names the error, and gh 2.105 writes an "event listen" hint to stderr on a SUCCESSFUL pr view and
# api call, which read into the PR fields and the attributed file list (2026-11-19).
gh() {
  local err rc=0
  err=$(mktemp) || return
  command gh "$@" 2>"$err" || { rc=$?; cat "$err" >&2; }
  rm -f "$err"
  return "$rc"
}

fj_detect() {
  local r rc=0
  r=$(so_forge_remote .) || rc=$?
  case $rc in
    0) ;;
    1) return 0 ;;
    2) die "$(git rev-parse --show-toplevel 2>/dev/null) is Forgejo-canonical, but none of its remotes is on a host SO_FORGEJO_HOSTS lists ($(so_forgejo_hosts)): add the Forgejo remote, or list its host in nightly-measure.conf" ;;
    *) die "picking the forge failed (so_forge_remote rc $rc)" ;;
  esac
  remote=${r%% *} fj=${r#* } api=Forgejo forge=Forgejo
}

# fj_send METHOD PATH JSON: one authed write to the PR's Forgejo repo. A refusal ends stderr with
# Forgejo's reason (a protected branch, a 409 stale head), or so_forgejo_get's line naming the proxy
# that refused it before Forgejo saw it, which fail prints as its last line.
fj_send() {
  local out
  out=$(so_forgejo_get "$fj" "$2" -X "$1" -H 'Content-Type: application/json' --data-binary "$3") && return 0
  out=$(jq -r '.message // empty' <<<"$out" 2>/dev/null || printf '%s' "$out")
  [ -z "$out" ] || printf 'Forgejo: %s\n' "$out" >&2
  return 1
}

# pr_view FIELDS JQ: `gh pr view --json FIELDS -q JQ`; on Forgejo the API's PR in gh's field names,
# so one query reads both. Forgejo's mergeable reads false while it is still checking a pushed head,
# so false is UNKNOWN: catch_up polls it out, and the merge step names a real conflict.
pr_view() {
  [ -n "$fj" ] || { gh pr view "$pr" "${R[@]}" --json "$1" -q "$2"; return; }
  local raw
  raw=$(so_forgejo_get "$fj" "pulls/$pr") || return 1
  jq -r '{state: (if .merged then "MERGED" elif .state == "open" then "OPEN" else "CLOSED" end),
          baseRefName: .base.ref, url: .html_url, headRefOid: .head.sha, headRefName: .head.ref,
          isCrossRepository: (.head.repo.full_name != .base.repo.full_name), body: (.body // ""),
          mergeable: (if .mergeable then "MERGEABLE" else "UNKNOWN" end),
          createdAt: .created_at, mergedAt: .merged_at, labels: [.labels[]? | {name}],
          mergeCommit: {oid: (.merge_commit_sha // "")}} | '"$2" <<<"$raw"
}

# pr_edit_body: stdin becomes the PR body.
pr_edit_body() {
  [ -n "$fj" ] || { gh pr edit "$pr" "${R[@]}" --body-file -; return; }
  fj_send PATCH "pulls/$pr" "$(jq -Rsc '{body: .}')"
}

# pr_merge HEAD: merge pinned to HEAD, the full sha (Forgejo answers 409 to a short one).
pr_merge() {
  [ -n "$fj" ] || { gh pr merge "$pr" "${R[@]}" "$method" ${admin[@]+"${admin[@]}"} --match-head-commit "$1"; return; }
  fj_send POST "pulls/$pr/merge" "$(jq -nc --arg do "${method#--}" --arg h "$1" '{Do: $do, head_commit_id: $h}')"
}

# pr_files: the PR's changed paths, one a line, a rename's old path too (moving a file out of a
# Judge authority name is critical, validate_gate).
pr_files() {
  [ -n "$fj" ] || { gh_pr_files; return; }
  local page=1 got
  while got=$(so_forgejo_get "$fj" "pulls/$pr/files?limit=$SO_FORGEJO_PAGE&page=$page"); do
    jq -r '.[] | .filename, (.previous_filename // empty)' <<<"$got"
    [ "$(jq length <<<"$got")" -ge "$SO_FORGEJO_PAGE" ] || return 0
    page=$((page + 1))
  done
  return 1
}

# gh_pr_files: pr_files on GitHub. GitHub answers 422 "diff is taking too long to generate"
# (code not_available) for every page of a diff too big to render, so that one answer reads the
# same list from git: the base...head diff GitHub shows, a rename's old path too. Why: a train
# carrying two rebuilt 1M-line scenes never landed (unity-core-playground #3231, 2026-11-24).
gh_pr_files() {
  local out oids base head
  # stdout only: gh's stderr carries a hint even on success, and on a failure the API's error body is on stdout.
  out=$(gh api "repos/${pr_ref%#*}/pulls/$pr/files" --paginate --jq '.[] | .filename, (.previous_filename // empty)') && { [ -z "$out" ] || printf '%s\n' "$out"; return 0; }
  case $out in *not_available*) ;; *) printf '%s\n' "$out"; return 1 ;; esac
  oids=$(gh pr view "$pr" "${R[@]}" --json baseRefOid,headRefOid -q '.baseRefOid + " " + .headRefOid') || return 1
  read -r base head <<<"$oids"
  git fetch -q "$remote" "$base" "$head" || return 1
  git diff --name-status -M "$base...$head" | awk -F'\t' '{ print $NF } $1 ~ /^R/ { print $2 }'
}
