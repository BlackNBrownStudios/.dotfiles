# shellcheck shell=bash
# agent-land lib/core.sh: Shared plumbing: usage, die and fail with the land_failed record, the fresh-code re-run after a merge (rerun_if_moved), aq_retry, land_item_json, the checkout it works from when this cwd is not one of the PR's repo (land_home, land_head_wt, land_clone, land_clone_reap), and the network-error retry (net_error, net_retry); the forge calls are in lib/forge.sh.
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
  # --repo only redirects gh, so a Forgejo PR is re-run from a checkout of its repo, never with --repo.
  if [ -z "${pr_landed:-}" ]; then :
  elif [ -n "${fj:-}" ]; then
    next="; #$pr is merged and only its record is left: from a checkout of ${repo:-${fj#*/}}, re-run agent-land $pr${item:+ --item $item} to finish it"
  else
    next="; #$pr is merged and only its record is left: re-run agent-land $pr${repo:+ --repo $repo}${item:+ --item $item} to finish it"
  fi
  printf 'agent-land: %s failed: %s%s\n' "$1" "$2" "$next" >&2
  land_failed "$1" "$2$next"
  exit 1
}

lastline() { printf '%s' "$1" | tail -n 1; }

# land_src_sum: one checksum over the code this run sourced at its start (the entry point, its libs, ../lib). Never a
# failure: a file mid-replace by an autopull reads as changed code, not a silent exit under set -e and pipefail.
land_src_sum() { { cat -- "$SPLIT_DIR/agent-land" "$SPLIT_DIR"/lib/*.sh "$LAND_BIN"/../lib/*.sh || true; } 2>/dev/null | cksum; }

# rerun_if_moved: called once the PR merged. A landing waits minutes in its checks and the merge queue, and
# dotfiles-autopull may move the checkout this run's code came from meanwhile, rebuilding notes beside it, so
# the record steps would run the old libs against the new binary: #6158 renamed `notes ptask --agent` while
# #6163 was queued, and its retire and board close failed on clap's usage error (ar-10322). Changed code
# finishes the record as a fresh run of the merged path, the re-run fail() names: the merge-only flags go,
# --item and --repo are pinned, and prior_open rides along for a --partial hand-back. Once per landing.
rerun_if_moved() {
  [ -z "${AGENT_LAND_RERUN:-}" ] && [ "$(land_src_sum)" != "$LAND_SRC" ] || return 0
  local a=() i=0 rc=0
  while [ "$i" -lt "${#LAND_ARGV[@]}" ]; do
    case "${LAND_ARGV[i]}" in
    --verdict | --note) i=$((i + 2)) && continue ;;
    --admin | --outage | --ran-checks | --merge-commit) i=$((i + 1)) && continue ;;
    esac
    a+=("${LAND_ARGV[i]}") && i=$((i + 1))
  done
  [ -z "$item" ] || a+=(--item "$item")
  [ -n "${fj:-}" ] || [ -z "$repo" ] || a+=(--repo "$repo")
  echo "merge: agent-land's code changed on disk during this run, so a fresh run records #$pr"
  AGENT_LAND_RERUN=1 AGENT_LAND_PRIOR_OPEN=${prior_open:-} "$SPLIT_DIR/agent-land" "${a[@]}" || rc=$?
  # The fresh run starts inside this run's clone, so it never set clone_dir: a landing reaps it here, as the entry point's end would.
  [ "$rc" -ne 0 ] || land_clone_reap
  exit "$rc"
}

# iso_epoch TIME: the epoch seconds of an ISO TIME (GitHub's Z, Forgejo's +hh:mm, fractional seconds or not), or a
# failure on anything else. fmt.sh's JQ_EPOCH (the entry point sources it), not date -d, which BSD date (the mac-mini) lacks (ar-9207).
iso_epoch() { jq -ner --arg t "$1" "$JQ_EPOCH"' $t | epoch // empty' 2>/dev/null; }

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

# push_refused <git push output>: a refused push (a pre-push hook's failing check, a remote rejection).
# Git's own last line is only "error: failed to push some refs", so print the output under it (its
# last PUSH_SHOW lines) and fail on the first line that reads as an error, else the last line that is
# not git's boilerplate: that line is what the land-failed record keeps (ar-8482, #4899).
PUSH_SHOW=40
push_refused() {
  local rest why
  rest=$(printf '%s\n' "$1" | grep -Ev '^(error: failed to push some refs|hint: |To [^ ]+[:/]|[[:space:]]*$)' || true)
  why=$(printf '%s\n' "$rest" | grep -Ei -m1 'error|fatal|rejected|denied|fail' || true)
  [ -n "$why" ] || why=$(printf '%s\n' "$rest" | tail -n 1)
  printf 'agent-land: git push output (last %s lines):\n' "$PUSH_SHOW" >&2
  printf '%s\n' "$1" | tail -n "$PUSH_SHOW" | sed 's/^/  /' >&2
  fail push "${why:-$(lastline "$1")}"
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

# land_clone REPO PR WHY: run outside a checkout, agent-land works from its own clone of REPO, which a worker with
# none of the PR's repo has (ar-8499: ar-7889's lander on hp-victus built one by hand). GitHub only: land_home
# refuses a Forgejo repo first, since a GitHub clone of it is its mirror. Blobless and sparse (the
# top-level files plus the dirs in AGENT_LAND_CONE, which the gates read: tests/pick.sh, the workflows, the repo's
# CI docs), so unity-core-playground costs its history and no large files; its submodules stay unpopulated and
# pin_gate initialises the one a PR moves (clone_dir set). One clone for each PR under AGENT_LAND_CLONES (default
# ~/.cache/agent-land/clones), reused by a re-run and removed by land_clone_reap once the PR lands; one untouched
# for CLONE_KEEP_DAYS days is swept, so a PR that never lands leaves nothing for good. Then it enters the PR's own
# branch, so HEAD is the PR head (own_head). A merged PR whose branch is gone stays on the default branch: its
# merge proof needs no head. WHY is the refusal for a checkout that cannot be made.
CLONE_KEEP_DAYS=7
land_clone() {
  local repo=$1 pr=$2 why=$3 out ref cone root
  # shellcheck source=../../../lib/session-outcomes.sh
  . "$LAND_BIN/../lib/session-outcomes.sh"
  # shellcheck source=../../../../.config/shared-hooks/project-name.sh
  . "${PROJECT_NAME_LIB:-$LAND_BIN/../../.config/shared-hooks/project-name.sh}"
  root=${AGENT_LAND_CLONES:-${XDG_CACHE_HOME:-$HOME/.cache}/agent-land/clones}
  clone_dir=$root/${repo//\//--}-$pr
  cone=${AGENT_LAND_CONE:-.github .agent-land config docs scripts tests}
  mkdir -p "$root" || die "$why; and the clone dir $root cannot be made"
  find "$root" -mindepth 1 -maxdepth 1 -type d -mtime "+$CLONE_KEEP_DAYS" ! -path "$clone_dir" -exec rm -rf {} + 2>/dev/null || true
  if [ ! -e "$clone_dir/.git" ]; then
    out=$(host_creds git clone -q --filter=blob:none --sparse "https://github.com/$repo.git" "$clone_dir" 2>&1) || {
      rm -rf "$clone_dir"
      die "$why; and cloning $repo for it failed: $(lastline "$out")"
    }
  fi
  # Every run, so a clone cut short between the clone and this line gets its cone on the re-run.
  # shellcheck disable=SC2086  # one dir a word
  out=$(git -C "$clone_dir" sparse-checkout set $cone 2>&1) || die "$why; and sparse-checkout in the clone failed: $(lastline "$out")"
  cd "$clone_dir" || die "$why; and $clone_dir cannot be entered"
  ref=$(gh pr view "$pr" -R "$repo" --json baseRefName,headRefName,isCrossRepository -q 'select(.isCrossRepository | not) | .headRefName' 2>/dev/null) || ref=''
  if [ -z "$ref" ]; then
    echo "clone: no checkout of $repo here; working from $clone_dir on its default branch (the PR has no same-repo branch to enter)"
    return 0
  fi
  out=$(host_creds git fetch -q origin "+refs/heads/$ref:refs/remotes/origin/$ref" 2>&1) || {
    echo "clone: no checkout of $repo here; working from $clone_dir on its default branch: fetching $ref failed ($(lastline "$out"))"
    return 0
  }
  out=$(git checkout -q -B "$ref" --track "origin/$ref" 2>&1) || die "$why; and entering $ref in the clone failed: $(lastline "$out")"
  echo "clone: no checkout of $repo here; working from $clone_dir on $ref"
}

# land_home REPO PR WHY: the PR's repo is known (--repo, or the item's pr:) and this cwd is no checkout of it
# (WHY set: no checkout at all), so agent-land works from the repo's own clone, the one the project map names
# (so_pr_dir, trusted only when a remote has the repo's name), and sets home_dir. --repo once redirected gh alone:
# from a dotfiles worktree a Forgejo PR was read on its GitHub mirror, "Could not resolve PullRequest 2526"
# (ar-10329). Returns 0 when this cwd is that repo or it entered the clone; 1 when no clone is named and the repo
# is on GitHub (land_clone's case outside a checkout; inside one, own_repo refuses). A Forgejo repo with no clone
# named is refused here, before any forge read. WHY, when set, leads the refusal.
land_home() {
  local repo=$1 pr=$2 why=${3:-} dir rc=0 name=${1##*/}
  # shellcheck source=../../../lib/session-outcomes.sh
  . "$LAND_BIN/../lib/session-outcomes.sh"
  # shellcheck source=../../../../.config/shared-hooks/project-name.sh
  . "${PROJECT_NAME_LIB:-$LAND_BIN/../../.config/shared-hooks/project-name.sh}"
  # In a checkout, one whose remotes have no URL (rc 2) is left to own_repo, as before.
  if [ -z "$why" ]; then
    so_dir_repo . "${name,,}" || rc=$?
    [ "$rc" -eq 1 ] || return 0
  fi
  dir=$(so_pr_dir "$repo#$pr") || dir=''
  if [ -z "$dir" ]; then
    ! so_map_forgejo "$repo" >/dev/null 2>&1 || die "${why:-$PWD is not a checkout of $repo}; and $repo lands on Forgejo, and the project map names no clone of it here, so nothing was read: run it from a checkout of $repo"
    return 1
  fi
  cd "$dir" || die "${why:-$PWD is not a checkout of $repo}; and its clone $dir cannot be entered"
  home_dir=$dir
  echo "home: this is no checkout of $repo; working from its clone $dir (the project map)"
}

# land_head_wt: after land_home, the clone is seldom on the PR's branch, which an agent worktree of it holds:
# enter that worktree, so HEAD is the PR head (own_head). A fork head, a merged PR or a branch no worktree holds
# stays in the clone, where own_head names what is wrong.
land_head_wt() {
  local wt
  [ -n "$home_dir" ] && [ "$state" != MERGED ] && [ "$cross" != true ] && [ "$(git rev-parse HEAD 2>/dev/null)" != "$head_oid" ] || return 0
  wt=$(branch_worktree "$head_ref")
  [ -n "$wt" ] || return 0
  cd "$wt" || die "the worktree on $head_ref, $wt, cannot be entered"
  echo "home: entered $wt, the worktree on $head_ref"
}

# branch_worktree BRANCH -> the first worktree of this repo on BRANCH; nothing when none is (own_head, land_head_wt).
# awk reads to EOF: an early exit SIGPIPEs git and pipefail turns that into 141 with no line.
branch_worktree() {
  git worktree list --porcelain 2>/dev/null | awk -v b="branch refs/heads/$1" '/^worktree /{p = substr($0, 10)} $0 == b && !f { print p; f = 1 }'
}

# land_clone_reap: remove the clone land_clone made, once the PR is landed and recorded.
land_clone_reap() {
  [ -n "${clone_dir:-}" ] || return 0
  cd "$HOME" && rm -rf "$clone_dir"
}
