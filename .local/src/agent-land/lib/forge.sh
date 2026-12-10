# shellcheck shell=bash
# agent-land lib/forge.sh: The forge adapter: every call that differs between GitHub (gh) and Forgejo (so_forgejo_* through its API). The gh and Forgejo wrappers (gh, gh_read, fj_detect, fj_send) with their network retry, the PR reads and writes (pr_view, pr_edit_body, pr_merge, pr_files), commit statuses, whether .github/workflows runs, branch protection, the cross-repo PR search, and the check reads and waits. A step outside this file asks it for the fact; what it keeps outside is landing policy that differs by forge (the Forgejo catch-up bound, the checkout's own repo), not a forge call.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# gh_read <var> <gh args...>: gh's stdout in <var> and its stderr in gh_err, so a warning gh prints
# beside an answer is never part of it; returns gh's status.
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

# pr_merge HEAD: merge pinned to HEAD, the full sha (Forgejo answers 409 to a short one). A GitHub
# base with a merge queue takes the PR into the queue (--auto, pinned the same way) and this returns
# once the queue merged it (pr_queue_wait); --admin bypasses the queue, as GitHub lets it. A fork
# head is never enqueued, nor a --merge (foreign_merge's, or a train's): the queue squashes by its
# rule and would flatten the parent that --merge keeps.
pr_merge() {
  if [ -z "$fj" ] && [ "${#admin[@]}" -eq 0 ] && checks_policy && [ "$queue" = yes ]; then
    # A queue run carries no head repo for tests.yml's routing, so a fork's code would run on the
    # home pool; tests.yml's queue-guard refuses it there too.
    [ "$cross" != true ] || { echo "#$pr's head is on a fork, and the merge queue would run its code on the home pool: a fork PR merges only by the human's --admin landing" >&2; return 1; }
    [ "$method" != --merge ] || { echo "#$pr must land as a merge commit, and $base's merge queue squashes every PR: a merge-commit landing goes by the human's --admin" >&2; return 1; }
    # The enqueue time, less 2 min of clock skew: a removal event older than it is an earlier entry's.
    # A re-run on a PR already queued goes straight to the wait: gh pr merge says it is queued, exit 0.
    local since
    since=$(date -u -d '-2 min' +%Y-%m-%dT%H:%M:%SZ)
    gh pr merge "$pr" "${R[@]}" "$method" --auto --match-head-commit "$1" && pr_queue_wait "$1" "$since"
    return
  fi
  [ -n "$fj" ] || { gh pr merge "$pr" "${R[@]}" "$method" ${admin[@]+"${admin[@]}"} --match-head-commit "$1"; return; }
  fj_send POST "pulls/$pr/merge" "$(jq -nc --arg do "${method#--}" --arg h "$1" '{Do: $do, head_commit_id: $h}')"
}

# pr_queue_wait HEAD SINCE: the enqueued PR's wait, one read per QUEUE_POLL, until it reads MERGED (status
# 0), or its entry is gone with no auto-merge left to re-enter it on two reads in a row (GitHub clears
# auto-merge as it enqueues, and isInMergeQueue can lag it): the queue removed it, and status 1 with
# the removal's reason (only from an event at or after SINCE, the enqueue: an older one is an earlier
# entry's) and the failed jobs of the PR's newest merge_group run, so the lander fixes that red; with no such event and no merge_group run since SINCE it says the PR never entered the queue. A PR
# closed while queued says so. A read lost to the network is read again; the wait is capped by CHECKS_WAIT_TIMEOUT. Progress
# goes to fd 3, the caller's stderr, since pr_merge's own output is captured until it returns.
pr_queue_wait() {
  local nwo=${pr_ref%#*} since=${2:-} deadline=$((SECONDS + CHECKS_WAIT_TIMEOUT)) out st why runs run jobs gone=0 reads=0
  [ "$nwo" != "$pr_ref" ] || nwo=$repo
  echo "merge: #$pr is in $base's merge queue at ${1:0:8}; waiting for its merge_group run" >&3
  while [ "$SECONDS" -lt "$deadline" ]; do
    if out=$(gh api graphql -f o="${nwo%/*}" -f r="${nwo#*/}" -F n="$pr" -f query='query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) {
        state isInMergeQueue autoMergeRequest { enabledAt }
        timelineItems(last: 1, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt } } } } } }' 2>&1); then
      st=$(jq -r '.data.repository.pullRequest | if .state != "OPEN" then .state elif .isInMergeQueue or .autoMergeRequest then "QUEUED" else "REMOVED" end' <<<"$out" 2>/dev/null) || st=''
      case $st in
      MERGED) return 0 ;;
      CLOSED) echo "#$pr was closed while in $base's merge queue: reopen it and re-run agent-land, or drop the item" >&2; return 1 ;;
      QUEUED) gone=0 reads=$((reads + 1))
        [ $((reads % 10)) -ne 0 ] || echo "merge: #$pr still in $base's merge queue after $((reads * QUEUE_POLL))s" >&3 ;;
      REMOVED) gone=$((gone + 1))
        [ "$gone" -ge 2 ] || { sleep "$QUEUE_POLL"; continue; }
        why=$(jq -r --arg s "$since" '[.data.repository.pullRequest.timelineItems.nodes[] | select((.createdAt // $s) >= $s)]
          | if length == 0 then "" else (.[-1].reason // "no reason given") end' <<<"$out")
        jobs='its merge_group run is not found' run=''
        if runs=$(gh run list "${R[@]}" --event merge_group --limit 200 --json databaseId,headBranch,conclusion,createdAt 2>&1) &&
          run=$(jq -r --arg p "gh-readonly-queue/$base/pr-$pr-" --arg s "$since" '[.[] | select((.headBranch | startswith($p)) and (.createdAt // $s) >= $s)][0].databaseId // empty' <<<"$runs") && [ -n "$run" ]; then
          jobs=$(gh run view "$run" "${R[@]}" --json jobs -q '[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled") | .name] | join(", ")' 2>&1) || jobs=''
          jobs="run $run, failed: ${jobs:-none listed}"
        fi
        # No removal event and no merge_group run since the enqueue: GitHub cleared the auto-merge before
        # the PR ever entered the queue (a conflict with the base, an unmet requirement).
        [ -n "$why" ] || [ -n "$run" ] || { echo "#$pr never entered $base's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run (a conflict with $base or an unmet requirement); merge $base in, push, then re-run" >&2; return 1; }
        why=${why:-no removal event since the enqueue}
        echo "#$pr left $base's merge queue unmerged ($why; $jobs): fix the red on the PR (fix-ci), push, then re-run" >&2
        return 1 ;;
      *) net_error "$out" || { echo "reading #$pr's merge queue entry: $(lastline "$out")" >&2; return 1; } ;;
      esac
    else
      net_error "$out" || { echo "reading #$pr's merge queue entry: $(lastline "$out")" >&2; return 1; }
    fi
    sleep "$QUEUE_POLL"
  done
  echo "#$pr is still in $base's merge queue after ${CHECKS_WAIT_TIMEOUT}s: re-run agent-land to wait again, or read its merge_group run" >&2
  return 1
}

# pr_open_pending: the open, non-draft PRs on <base> other than this one whose run is in flight: a
# check run not completed, a status posted pending, or no check on the head yet (a push seconds old
# registers its runs after it). EXPECTED, a required status nobody has posted, may wait on a person,
# so it is not in flight. One "<number> <head oid>" a line (landing_turn). GitHub only.
pr_open_pending() {
  [ -z "$fj" ] || return 0
  local out
  out=$(gh pr list "${R[@]}" --base "$base" --state open --limit 100 --json number,isDraft,headRefOid,statusCheckRollup 2>/dev/null) || return 1
  # bounded: a number, flag or timestamp
  jq -r --argjson n "$pr" '.[] | select(.number != $n and (.isDraft | not))
    | select((.statusCheckRollup | length) == 0 or any(.statusCheckRollup[]?;
        (.__typename == "CheckRun" and .status != "COMPLETED") or (.__typename == "StatusContext" and .state == "PENDING")))
    | "\(.number) \(.headRefOid)"' <<<"$out"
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

# pr_statuses SHA: the commit's statuses as one JSON array, every page (CI statuses posted after a
# verdict would push it off the first one); Forgejo's own list, not so_forgejo_checks, which reads a
# warning as a pass.
pr_statuses() {
  if [ -n "$fj" ]; then so_forgejo_statuses "$fj" "$1"
  else gh api "repos/${pr_ref%#*}/commits/$1/statuses?per_page=100" --paginate | jq -cs 'add // []'; fi
}

# pr_post_status SHA STATE CONTEXT DESCRIPTION: one commit status on SHA; a refusal ends stderr with the forge's reason.
pr_post_status() {
  if [ -n "$fj" ]; then
    fj_send POST "statuses/$1" "$(jq -nc --arg s "$2" --arg c "$3" --arg d "$4" '{state: $s, context: $c, description: $d}')"
  else
    gh api "repos/${pr_ref%#*}/statuses/$1" -X POST -f "state=$2" -f "context=$3" -f "description=$4" >/dev/null
  fi
}

# pr_open_naming ITEM [OWNER]: the open PRs of the PR's owner whose body may name ITEM, as gh's JSON (number,
# repository, body, forge: gh or fj), from GitHub's body search and from every open PR of that owner on
# Forgejo (fj_open_prs) whenever SO_FORGEJO_HOSTS lists a host, on a landing from either forge. Why: the
# private repo moved to Forgejo, and public #4351 closed ar-7141 while private #103 naming it was open
# (2026-12-01, ar-646); the mirror case, a Forgejo landing that never searched GitHub, closed ar-7188 on
# private #106 while public #4357 stayed open (2026-12-01, ar-7279). OWNER, when given, is searched in place of
# the PR's own, on Forgejo only (GitHub has no such owner to search): the private repo is the Forgejo user's, not the org the public repo moved to (2026-12-08, ar-8123:
# the org's search listed no private PR, so the overlay gate refused a head whose private PR was open).
pr_open_naming() {
  local gh_hits fj_hits owner=${2:-${pr_ref%%/*}}
  if [ -n "${2:-}" ]; then gh_hits='[]'; else
    gh_hits=$(gh_open_prs "$owner" --match body --limit 100 --json number,repository,body -- "Item: $1") ||
      { printf '%s' "$gh_hits"; return 1; }
  fi
  fj_hits=$(fj_open_prs "$owner") || { printf '%s' "$fj_hits"; return 1; }
  jq -s '(.[0] | map(. + {forge: "gh"})) + (.[1] | map(. + {forge: "fj"}))' <<<"$gh_hits$fj_hits" 2>&1
}

# gh_open_prs OWNER SEARCH-ARGS...: GitHub's search of OWNER's open PRs. On a Forgejo landing, an owner that
# GitHub has no user for has no GitHub PRs there, so it lists none; an owner that exists but cannot be
# searched (a token without its org), and any other failure, refuse.
gh_open_prs() {
  local out owner=$1
  out=$(gh search prs --owner "$owner" --state open "${@:2}" 2>&1) || {
    if [ -n "$fj" ] && [[ "$out" == *"cannot be searched either because the resources do not exist"* ]] &&
      ! gh api "users/$owner" >/dev/null 2>&1; then
      out='[]'
    else
      printf '%s' "$out"; return 1
    fi
  }
  printf '%s' "$out"
}

# pr_open_listed HITS: every open PR of the owner, in pr_open_naming's shape: GitHub's in one search with no
# body query, beside the Forgejo ones HITS (pr_open_naming's list) already holds whole. plan_pr_gate asks for
# it only when the item's plan names a PR. A list OPEN_PRS_MAX long may be cut short, so it refuses.
OPEN_PRS_MAX=1000 # the most results one GitHub search returns
pr_open_listed() {
  local gh_all owner=${pr_ref%%/*}
  gh_all=$(gh_open_prs "$owner" --limit "$OPEN_PRS_MAX" --json number,repository,body) || { printf '%s' "$gh_all"; return 1; }
  [ "$(jq length <<<"$gh_all" 2>/dev/null)" != "$OPEN_PRS_MAX" ] ||
    { echo "GitHub lists $OPEN_PRS_MAX or more open PRs for $owner, more than one search returns"; return 1; }
  jq -s '(.[0] | map(. + {forge: "gh"})) + (.[1] | map(select(.forge == "fj")))' <<<"$gh_all$1" 2>&1
}

# fj_open_prs OWNER: OWNER's open PRs in every repo on Forgejo, in gh's search shape. Forgejo has no
# body search a script can trust (its keyword index may be off), so this lists them all, a page of
# SO_FORGEJO_PAGE at a time, and split_gate and plan_pr_gate read them.
# On a GitHub landing, an owner Forgejo has no user for has no PRs there, so it lists none. That is asked first, of the public
# user lookup without the token (a 404 with Forgejo's own "does not exist" message, so a proxy's 404 is no answer), not read from the search's 400: a token without read:issue gets a 403 for every owner
# and a worker with no token gets none, so a GitHub org with no Forgejo namesake could never land (ar-7359, since #4360).
# A private Forgejo org reads 404 there too (assumed: none shares a GitHub owner's name).
# Any other failure, including an unanswered lookup, goes on to the search, which refuses loudly, never passes on an empty list.
# One host: the listed hosts are one instance under its LAN and public names, and a Forgejo landing asks the host it already holds a token for.
fj_open_prs() {
  local host out rows all='' page=1
  host=${fj%%/*}
  [ -n "$host" ] || read -r host _ <<<"$(so_forgejo_hosts)"
  [ -n "$host" ] || { echo '[]'; return 0; }
  if [ -z "$fj" ] && out=$("${SO_CURL:-curl}" -s -w '\n%{http_code}' --max-time 30 "https://$host/api/v1/users/$1" 2>/dev/null) &&
    [ "${out##*$'\n'}" = 404 ] && [[ "$(jq -rR 'fromjson? | .message? // empty' <<<"${out%$'\n'*}" 2>/dev/null)" == *[Dd]oes\ not\ exist* ]]; then
    echo '[]'; return 0
  fi
  [ -n "${SO_FORGEJO_TOKEN:-}" ] || so_forgejo_auth "$host/$1" || { echo "Forgejo: $SO_FORGEJO_ERR"; return 1; }
  while :; do
    # out holds curl's stderr, then the body: the message is read from the JSON line.
    out=$(so_forgejo_get "$host/issues" "search?type=pulls&state=open&owner=$1&limit=$SO_FORGEJO_PAGE&page=$page" 2>&1) ||
      { echo "Forgejo issues/search on $host: $(lastline "$out")"; return 1; }
    # Each page's rows join a shell string and are slurped once at the end: passed back to jq as
    # --argjson, every PR body so far rode in argv, past ARG_MAX once the owner had enough open PRs.
    rows=$(jq -c 'if type == "array" then .[] | {number, repository: {nameWithOwner: .repository.full_name}, body} else error end' <<<"$out") ||
      { echo "Forgejo issues/search on $host: not a PR list"; return 1; }
    all+=${rows:+$rows$'\n'}
    [ "$(jq length <<<"$out")" -ge "$SO_FORGEJO_PAGE" ] || break
    page=$((page + 1))
  done
  printf '%s' "$all" | jq -cs . || { echo "Forgejo issues/search on $host: could not join the pages"; return 1; }
}

# pr_runs: the workflow runs on HEAD as gh's JSON. GitHub only: Forgejo has no run list a script reads here.
pr_runs() {
  gh run list "${R[@]}" --commit "$(git rev-parse HEAD)" --json databaseId,status,conclusion,workflowName,event,createdAt,startedAt 2>&1
}

# pr_checks_read VAR GH-ARGS...: `gh pr checks` output into VAR (gh_read: stderr in gh_err, gh's status back).
pr_checks_read() {
  gh_read "$1" pr checks "$pr" "${R[@]}" "${@:2}"
}

# pr_runs_read VAR GH-ARGS...: `gh run list` for HEAD's runs into VAR, as pr_checks_read.
pr_runs_read() {
  gh_read "$1" run list "${R[@]}" "${@:2}"
}

# pr_rollup_read VAR: the PR's statusCheckRollup JSON into VAR, as pr_checks_read.
pr_rollup_read() {
  gh_read "$1" pr view "$pr" "${R[@]}" --json statusCheckRollup
}

# pr_runs_workflows: whether this forge runs .github/workflows (GitHub does, Forgejo does not).
pr_runs_workflows() { [ -z "$fj" ]; }

# pr_checks_watch SECONDS: wait up to SECONDS on the PR's checks, as `gh pr checks --watch --fail-fast` did:
# the last read's output and status come back, 0 all green, 1 a failed check or a failed read, 124 at
# SECONDS. GitHub sends no event the CLI can await, so this is the one sampling loop, at one cadence:
# a plain `gh pr checks` (8 while one is pending) every CHECKS_PENDING_POLL s, which the gh wrapper
# routes to the App. The wrapper never routes a --watch, so each watcher spent 4 GraphQL calls per
# 30 s of the human's own budget. The clock is land_waited, so a test moves it without sleeping.
pr_checks_watch() {
  local t0 left out rc
  t0=$(land_waited) || return 1
  while :; do
    left=$(($1 - $(land_waited) + t0))
    [ "$left" -gt 0 ] || return 124
    rc=0
    out=$(timeout "$left" gh pr checks "$pr" "${R[@]}" 2>&1) || rc=$?
    [ "$rc" -eq 8 ] || { printf '%s\n' "$out"; return "$rc"; }
    sleep "$((left < CHECKS_PENDING_POLL ? left : CHECKS_PENDING_POLL))"
  done
}

# pr_head_checks SHA: Forgejo's statuses on SHA in gh's check shape, for pr-ci.sh's ci.
pr_head_checks() {
  so_forgejo_checks "$fj" "$1" 2>&1
}

# pr_reopen: close and reopen the PR, so GitHub sends a reopened event and starts its pull_request runs
# (outage_retrigger). GitHub only. A reopen that fails leaves the PR closed, so it stops at checks naming
# the command that reopens it.
pr_reopen() {
  local out
  out=$(gh pr close "$pr" "${R[@]}" 2>&1) || fail checks "closing #$pr to re-trigger its CI: $(lastline "$out")"
  out=$(gh pr reopen "$pr" "${R[@]}" 2>&1) || fail checks "#$pr is closed and its reopen failed ($(lastline "$out")): gh pr reopen $pr${R[*]:+ ${R[*]}}, then re-run"
}

# pr_wait_checks: wait for the PR's checks on its forge: gh's watch, or Forgejo's status polling.
pr_wait_checks() {
  [ -z "$fj" ] || { fj_wait_checks; return; }
  wait_checks
}

# pr_branch_policy REPO BASE: what BASE asks of a head's checks, into strict (a head behind it is
# refused), required (a head with no passing status is refused) and required_names (the contexts
# GitHub names), each as checks_policy leaves it; strict and required start at yes and no.
# Forgejo: the protection rule named BASE. enable_status_check refuses a head without passing
# statuses (required), block_on_outdated_branch a head that is behind (strict); none: neither.
pr_branch_policy() {
  local repo=$1 base=$2 out
  if [ -n "$fj" ]; then
    out=$(so_forgejo_get "$fj" branch_protections 2>/dev/null) || return 0
    ! jq -e --arg b "$base" 'any(.[]; .rule_name == $b and .enable_status_check)' <<<"$out" >/dev/null 2>&1 || required=yes
    jq -e --arg b "$base" 'any(.[]; .rule_name == $b and .block_on_outdated_branch)' <<<"$out" >/dev/null 2>&1 || strict=no
    return 0
  fi
  out=$(gh api "repos/$repo/rules/branches/$base" 2>/dev/null) || return 0
  ! jq -e 'any(.[]; .type == "merge_queue")' <<<"$out" >/dev/null 2>&1 || queue=yes
  ! jq -e 'any(.[]; .type == "required_status_checks" and (.parameters.required_status_checks // [] | length) > 0)' <<<"$out" >/dev/null 2>&1 || required=yes
  required_names=$(jq -c '[.[] | select(.type == "required_status_checks") | .parameters.required_status_checks[]?.context]' <<<"$out" 2>/dev/null) || required_names='[]'
  jq -e 'all(.[]; .type != "required_status_checks" or .parameters.strict_required_status_checks_policy != true)' <<<"$out" >/dev/null 2>&1 || return 0
  if out=$(gh api "repos/$repo/branches/$base/protection" 2>&1); then
    ! jq -e '(.required_status_checks.contexts // []) + (.required_status_checks.checks // []) | length > 0' <<<"$out" >/dev/null 2>&1 || required=yes
    required_names=$(jq -c --slurpfile r <(printf '%s\n' "$required_names") '$r[0] + (.required_status_checks.contexts // []) + [(.required_status_checks.checks // [])[]?.context] | unique' <<<"$out" 2>/dev/null) || required_names='[]'
    jq -e '.required_status_checks.strict == true' <<<"$out" >/dev/null 2>&1 || strict=no
  else
    case "$out" in *'(HTTP 404)'*) strict=no ;; esac
  fi
}
