# shellcheck shell=bash
# agent-land lib/forge.sh: The forge adapter: every call that differs between GitHub (gh) and Forgejo (so_forgejo_* through its API). The gh and Forgejo wrappers (gh, gh_read, fj_detect, fj_send) with their network retry, the PR reads and writes (pr_view, pr_edit_body, pr_merge, pr_files), commit statuses, whether .github/workflows runs, branch protection, the cross-repo PR search, and the check reads and waits. A step outside this file asks it for the fact; what it keeps outside is landing policy that differs by forge (the Forgejo catch-up bound, the checkout's own repo), not a forge call.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# gh_read <var> <gh args...>: gh's stdout in <var> and its stderr in gh_err, so a warning gh prints
# beside an answer is never part of it; returns gh's status.
gh_read() {
  local var=$1 errf rc=0 got
  shift
  errf=$(scratch_mktemp) || fail checks "mktemp: no scratch for a gh read"
  got=$(gh "$@" 2>"$errf") || rc=$?
  gh_err=$(<"$errf")
  rm -f "$errf"
  printf -v "$var" '%s' "$got"
  return "$rc"
}

# gh: gh with its stderr held back unless it fails. The steps capture 2>&1 so a failure's last line
# names the error, and gh 2.105 writes an "event listen" hint to stderr on a SUCCESSFUL pr view and
# api call, which read into the PR fields and the attributed file list (2026-11-19).
# A checkout reaped under a running landing leaves no cwd, and every sh or bash started there prints a
# "shell-init: ... getcwd" warning: the gh wrapper's helpers after gh's own error, so a step's lastline
# named the warning and a network error was never read again, and the rm below (Claude's rm-guard is a
# sh script) on a success too, into a caller's 2>&1 and on to jq (ar-9819). So the whole call runs from
# / (off_reaped).
gh() {
  pwd -P >/dev/null 2>&1 || { (off_reaped gh "$@"); return; }
  local err rc=0
  err=$(scratch_mktemp) || return
  command gh "$@" 2>"$err" || { rc=$?; cat "$err" >&2; }
  rm -f "$err"
  return "$rc"
}

# off_reaped CMD...: CMD, run in a subshell. A cwd reaped under the landing is left for /, with the PR's
# repo in GH_REPO for CMD, as the checkout named it before (pr_ref, from the PR's URL); -R, when R
# carries it, still wins. A cwd that is still there runs CMD as it is.
off_reaped() {
  if ! pwd -P >/dev/null 2>&1; then
    cd / 2>/dev/null || return
    [[ "${pr_ref:-}" != */*#* ]] || [ -n "${GH_REPO:-}" ] || local -x GH_REPO="${pr_ref%#*}"
  fi
  "$@"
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
  if queue_base; then
    # A queue run carries no head repo for tests.yml's routing, so a fork's code would run on the
    # home pool; tests.yml's queue-guard refuses it there too.
    [ "$cross" != true ] || { echo "#$pr's head is on a fork, and the merge queue would run its code on the home pool: a fork PR merges only by the human's --admin landing" >&2; return 1; }
    [ "$method" != --merge ] || { echo "#$pr must land as a merge commit, and $base's merge queue squashes every PR: a merge-commit landing goes by the human's --admin" >&2; return 1; }
    # The enqueue time, less 2 min of clock skew: a removal event older than it is an earlier entry's.
    # A re-run on a PR already queued goes straight to the wait: gh pr merge says it is queued, exit 0.
    # GNU date reads -d @N, BSD date (the mac-mini) -r N; an empty SINCE would let pr_queue_wait take every old
    # removal event as this entry's, so an unknown one enqueues nothing (ar-9118).
    local now since
    now=$(date +%s) && since=$(date -u -d "@$((now - 120))" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null ||
      date -u -r "$((now - 120))" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null) && [ -n "$since" ] ||
      { echo "pr_merge: no enqueue time for #$pr (date +%s, then -d @N for GNU or -r N for BSD, failed), so it was not enqueued" >&2; return 1; }
    # Only pr_queue_wait's conflict returns 3 (merge_conflicted); a failed enqueue is 1 whatever gh exits.
    gh pr merge "$pr" "${R[@]}" "$method" --auto --match-head-commit "$1" || return 1
    pr_queue_wait "$1" "$since"
    return
  fi
  [ -n "$fj" ] || { gh pr merge "$pr" "${R[@]}" "$method" ${admin[@]+"${admin[@]}"} --match-head-commit "$1"; return; }
  fj_send POST "pulls/$pr/merge" "$(jq -nc --arg do "${method#--}" --arg h "$1" '{Do: $do, head_commit_id: $h}')"
}

# pr_dequeue: a PR in its GitHub base's merge queue (an earlier run's enqueue) is taken out of it
# (dequeuePullRequest) before catch_up merges the base into its head, and on queue_conflict's exit 3:
# GitHub refuses any push to a queued PR's branch (GH006), both catch_up's own push and the lander's push of a resolved conflict
# (#5689, ar-9376). A conflicting head is dequeued too: it needs that push, and cannot merge from the
# queue. Status 1 only when the PR is still queued after a failed dequeue, naming the hand step; a
# failed read says the hand step and returns 0, as the PR may not be queued at all.
pr_dequeue() {
  [ -z "$fj" ] && checks_policy && [ "$queue" = yes ] || return 0
  local nwo=${pr_ref%#*} out id
  [ "$nwo" != "$pr_ref" ] || nwo=$repo
  local hand="gh api graphql -f query='mutation { dequeuePullRequest(input: {id: \"<node-id>\"}) { clientMutationId } }' (<node-id>: gh pr view $pr --json id -q .id)"
  if ! id=$(pr_queued_id); then
    echo "agent-land: could not read whether #$pr is in $base's merge queue ($(lastline "$id")): if it is, GitHub refuses a push to its head until it is dequeued: $hand" >&2
    return 0
  fi
  [ -n "$id" ] || return 0
  hand=${hand//"<node-id>"/$id}
  if ! out=$(gh api graphql -f id="$id" -f query='mutation($id: ID!) { dequeuePullRequest(input: {id: $id}) { clientMutationId } }' 2>&1); then
    # The queue may have merged or removed it since the read: only a PR still queued fails.
    if id=$(pr_queued_id) && [ -z "$id" ]; then
      echo "fetch: #$pr left $base's merge queue on its own before the dequeue"
      return 0
    fi
    echo "agent-land: #$pr is in $base's merge queue, which refuses a push to its head, and the dequeue failed ($(lastline "$out")): dequeue it ($hand), then re-run" >&2
    return 1
  fi
  echo "fetch: took #$pr out of $base's merge queue, since GitHub refuses a push to a queued PR's head; the landing enqueues it again once its checks pass"
}

# pr_queued_id: the PR's node id when it is OPEN and in its base's merge queue, empty when it is not
# (merged or closed reads as not queued); status 1 with gh's error or the answer on a failed read.
pr_queued_id() {
  local nwo=${pr_ref%#*} out
  [ "$nwo" != "$pr_ref" ] || nwo=$repo
  out=$(gh api graphql -f o="${nwo%/*}" -f r="${nwo#*/}" -F n="$pr" -f query='query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) { id state isInMergeQueue } } }' 2>&1) || { printf '%s\n' "$out"; return 1; }
  jq -er '.data.repository.pullRequest | if .state != null and .state != "OPEN" then "" elif .isInMergeQueue == true then .id elif .isInMergeQueue == false then "" else error("no isInMergeQueue") end' <<<"$out" 2>/dev/null || { printf '%s\n' "$out"; return 1; }
}

# pr_queue_wait HEAD SINCE: the enqueued PR's wait, one read per QUEUE_POLL, until it reads MERGED (status
# 0), or its entry is gone with no auto-merge left to re-enter it on two reads in a row (GitHub clears
# auto-merge as it enqueues, and isInMergeQueue can lag it): the queue removed it, and status 1 with
# the removal's reason (only from an event at or after SINCE, the enqueue: an older one is an earlier
# entry's) and the failed jobs of the PR's newest merge_group run, so the lander fixes that red (queue_removed words it); with no such event and no merge_group run since SINCE it says the PR never entered the queue, and a removal for a conflict (reason merge_conflict) reads no run and says to merge <base> in. A PR whose mergeable reads CONFLICTING is never enqueued, though its auto-merge stays set (GitHub never enqueues a dirty PR, #6146 waited out CHECKS_WAIT_TIMEOUT on it): it reads as removed, and with no removal event it reads no run and says to merge <base> in (ar-10351). Both conflicts return status 3, which agent-land exits on as queue_conflict's exit 3 (merge_conflicted, ar-10224).
# That verdict needs a good read of the run list: a failed read (not the network's) exits 1 naming gh's error and the
# removal reason if any, never "never entered".
# A PR closed while queued says so. A read lost to the network is read again, and one GitHub answers with a rate limit (a
# spent bucket, a secondary limit, a 429) after a QUEUE_POLL more, a minute in all, as GitHub asks after a secondary limit:
# a `gh api graphql` read is no read to the gh wrapper, so its rate-limit wait never covers this one (ar-10568: #6320 and
# #6339 failed their landings queued, 2026-12-18). The wait is capped by CHECKS_WAIT_TIMEOUT; one that ends on a rate limit
# says so and stamps no queue stall, since the PR's state is unread. Progress
# goes to fd 3, the caller's stderr, since pr_merge's own output is captured until it returns.
# A removal by hand (reason manual) is no red when queue_by_hand reads it as one: it says who removed it and the run's state.
pr_queue_wait() {
  local nwo=${pr_ref%#*} since=${2:-} deadline=$((SECONDS + CHECKS_WAIT_TIMEOUT)) out st ev why who runs sel run rstatus rconc hand hrc jobs readerr rated='' gone=0 reads=0
  [ "$nwo" != "$pr_ref" ] || nwo=$repo
  echo "merge: #$pr is in $base's merge queue at ${1:0:8}; waiting for its merge_group run" >&3
  while [ "$SECONDS" -lt "$deadline" ]; do
    out=$(gh api graphql -f o="${nwo%/*}" -f r="${nwo#*/}" -F n="$pr" -f query='query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) {
        state mergeable isInMergeQueue autoMergeRequest { enabledAt }
        timelineItems(last: 1, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt actor { login } } } } } } }' 2>&1) &&
    st=$(jq -r '.data.repository.pullRequest | if .state != "OPEN" then .state elif .isInMergeQueue then "QUEUED" elif .autoMergeRequest and .mergeable != "CONFLICTING" then "QUEUED" else "REMOVED" end' <<<"$out" 2>/dev/null) || st=''
    case $st in
    MERGED) return 0 ;;
    CLOSED) echo "#$pr was closed while in $base's merge queue: reopen it and re-run agent-land, or drop the item" >&2; return 1 ;;
    QUEUED) gone=0 rated='' reads=$((reads + 1))
      [ $((reads % 10)) -ne 0 ] || echo "merge: #$pr still in $base's merge queue after $((reads * QUEUE_POLL))s" >&3 ;;
    REMOVED) gone=$((gone + 1)) rated=''
      [ "$gone" -ge 2 ] || { sleep "$QUEUE_POLL"; continue; }
      ev=$(jq -r --arg s "$since" '[.data.repository.pullRequest.timelineItems.nodes[] | select((.createdAt // $s) >= $s)]
        | if length == 0 then "" else (.[-1] | [.reason // "no reason given", .actor.login // ""] | @tsv) end' <<<"$out")
      why=${ev%%$'\t'*} who=${ev#*$'\t'}
      [ -n "$why" ] || [ "$(jq -r .data.repository.pullRequest.mergeable <<<"$out")" != CONFLICTING ] || { echo "#$pr never entered $base's merge queue: its head conflicts with $base (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR, though its auto-merge stays set; merge origin/$base in, resolve, push, then re-run agent-land" >&2; return 3; }
      jobs='its merge_group run is not found' run='' rstatus='' rconc='' red='' hand='' sel='' readerr=''
      if [ "$why" = merge_conflict ]; then :
      elif ! runs=$(gh run list "${R[@]}" --event merge_group --limit 200 --json databaseId,headBranch,status,conclusion,createdAt 2>&1); then
        ! net_error "$runs" || { sleep "$QUEUE_POLL"; continue; }
        readerr=$(lastline "$runs")
      elif ! sel=$(jq -r --arg p "gh-readonly-queue/$base/pr-$pr-" --arg s "$since" '[.[] | select((.headBranch | startswith($p)) and (.createdAt // $s) >= $s)][0] // empty
          | [.databaseId, .status // "", .conclusion // ""] | map(tostring) | join("|")' <<<"$runs" 2>&1); then
        readerr="unreadable answer: $(lastline "$sel")" sel=''
      else
        # "|", not a tab: IFS whitespace collapses, so an empty status would shift the conclusion into it.
        IFS='|' read -r run rstatus rconc <<<"$sel"
        if [ "$why" = manual ] && [ -z "$run" ]; then hand='no merge_group run since the enqueue'; fi
      fi
      if [ -n "$run" ]; then
        if [ "$why" = manual ]; then
          hrc=0 hand=$(queue_by_hand "$run" "$rstatus" "$rconc") || hrc=$?
          case $hrc in 1) hand='' ;; 2) sleep "$QUEUE_POLL"; continue ;; 3) readerr=$hand hand='' ;; esac
        fi
        if [ -z "$hand" ] && [ -z "$readerr" ]; then
          jobs=$(gh run view "$run" "${R[@]}" --json jobs -q '[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled") | .name] | join(", ")' 2>&1) || jobs=''
          jobs="run $run, failed: ${jobs:-none listed}"
        fi
      fi
      queue_removed "$why" "$who" "$run" "$hand" "$readerr" "$jobs" >&2
      [ "$why" != merge_conflict ] || return 3
      return 1 ;;
    *) case "$(lastline "$out")" in
      *'rate limit'* | *'HTTP 429'*) echo "merge: GitHub rate limited the read of #$pr's queue entry ($(lastline "$out")); reading again in $((2 * QUEUE_POLL))s" >&3; rated="GitHub rate limited #$pr's last merge queue read, ${CHECKS_WAIT_TIMEOUT}s into the wait, so its state is unread"; sleep "$QUEUE_POLL" ;;
      *) net_error "$out" || { echo "reading #$pr's merge queue entry: $(lastline "$out")" >&2; return 1; } ;;
      esac ;;
    esac
    sleep "$QUEUE_POLL"
  done
  [ -n "$rated" ] || { queue_stall_stamp "$1"; rated="#$pr is still in $base's merge queue after ${CHECKS_WAIT_TIMEOUT}s"; }
  echo "$rated: re-run agent-land to wait again, or read its merge_group run" >&2
  return 1
}

# queue_stall_stamp HEAD: a wait that timed out with the PR still queued is the queue's stall, not the PR's
# fault (ar-9179: 12 green PRs each spent 2 land tries at position 59 and got their own board row). The
# item gets `queue_stall: <head> <base> <base tip> <epoch>`, which fleet-dispatch own_parked_pr reads
# (queue_stall_held): the item stays parked while the base tip has not moved, and its try is given back once
# per head when it does. No item, or
# a tip read that fails, stamps nothing, and the try counts as before.
queue_stall_stamp() {
  local tip
  [ -n "${item:-}" ] || return 0
  tip=$(timeout 30 git ls-remote origin "refs/heads/$base" 2>/dev/null | awk -v r="refs/heads/$base" '$2 == r { print $1 }')
  [ -n "$tip" ] || return 0
  aq_retry set "$item" "queue_stall=$1 $base $tip $(date +%s)" >/dev/null 2>&1 || return 0
}

# queue_removed WHY WHO RUN HAND READERR JOBS: what the lander does about a PR the queue removed unmerged, one line
# on stdout (pr_queue_wait). WHY is the removal event's reason ('' with none since the enqueue), RUN the newest
# merge_group run since the enqueue, HAND queue_by_hand's no-red state, READERR a failed run read, JOBS the run's failed jobs.
queue_removed() {
  local why=$1 who=$2 run=$3 hand=$4 readerr=$5 jobs=$6
  # merge_conflict (GitHub's lowercase reason, seen on #5743): the head no longer merges onto the base or an
  # entry ahead of it, so there is no red, and no run is read.
  [ "$why" != merge_conflict ] || { echo "#$pr left $base's merge queue unmerged (merge_conflict): its head conflicts with $base or an entry ahead of it in the queue, no red to fix; merge origin/$base in (once that entry lands), resolve, push, then re-run agent-land"; return; }
  # A failed read says nothing about whether a merge_group run exists, so it never reads as "never entered".
  [ -z "$readerr" ] || { echo "#$pr is out of $base's merge queue unmerged (${why:-no removal event since the enqueue}), and its merge_group runs could not be read ($readerr): read them (gh run list --event merge_group); a red run is fixed on the PR, no run since the enqueue means merge $base in; push, then re-run"; return; }
  [ -z "$hand" ] || { echo "#$pr was removed from $base's merge queue by hand (manual${who:+, by $who}; $hand): no red to fix; re-run agent-land once $base's queue should take it again"; return; }
  # No removal event and no merge_group run since the enqueue: GitHub cleared the auto-merge before
  # the PR ever entered the queue (a conflict with the base, an unmet requirement).
  [ -n "$why" ] || [ -n "$run" ] || { echo "#$pr never entered $base's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run (a conflict with $base or an unmet requirement); merge $base in, push, then re-run"; return; }
  echo "#$pr left $base's merge queue unmerged (${why:-no removal event since the enqueue}; $jobs): fix the red on the PR (fix-ci), push, then re-run"
}

# queue_by_hand RUN STATUS CONCLUSION: whether a removal by hand (reason manual) left no red. A person emptied
# the queue while the run was still going, or it ended cancelled, success, neutral or skipped, and no job of it
# failed or timed out: status 0 and the run's state (#5415, run 48902357635). Status 1 is a red run, that red.
# A failed read of its jobs is 2 when it is the network's (read again), else 3 and the read error, never a red.
queue_by_hand() {
  local red
  [ "$2" != completed ] || [[ $3 =~ ^(cancelled|success|neutral|skipped)$ ]] || return 1
  if ! red=$(gh run view "$1" "${R[@]}" --json jobs -q '[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name] | join(", ")' 2>&1); then
    net_error "$red" && return 2
    echo "run $1's jobs: $(lastline "$red")"
    return 3
  fi
  [ -z "$red" ] || return 1
  if [ "$2" = completed ]; then echo "run $1 ended $3"; else echo "run $1 still ${2//_/ }"; fi
}

# pr_open_pending: the open, non-draft PRs on <base> other than this one whose run is in flight: a
# check run not completed, a status posted pending, or no check on the head yet (a push seconds old
# registers its runs after it). EXPECTED, a required status nobody has posted, may wait on a person,
# so it is not in flight, nor is a pending status the base's QUEUE_STATUSES_FILE names (one context a
# line): that PR waits for a turn in the repo's own landing queue, maybe behind this one, and lands
# nothing until it gets it (unity-core-playground's "Landing lane" held a train's merge-up 3600 s, ar-9892).
# One "<number> <head oid>" a line (landing_turn). GitHub only.
pr_open_pending() {
  [ -z "$fj" ] || return 0
  local out waits
  out=$(gh pr list "${R[@]}" --base "$base" --state open --limit 100 --json number,isDraft,headRefOid,statusCheckRollup 2>/dev/null) || return 1
  waits=$(git show "$remote/$base:$QUEUE_STATUSES_FILE" 2>/dev/null | grep -v -E '^[[:space:]]*(#|$)' | jq -Rn '[inputs]') || waits='[]'
  # bounded: a number, flag or timestamp
  jq -r --argjson n "$pr" --argjson waits "${waits:-[]}" '.[] | select(.number != $n and (.isDraft | not))
    | select((.statusCheckRollup | length) == 0 or any(.statusCheckRollup[]?;
        (.__typename == "CheckRun" and .status != "COMPLETED")
        or (.__typename == "StatusContext" and .state == "PENDING" and (.context as $c | any($waits[]; . == $c) | not))))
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

# gh_pr_files: pr_files on GitHub (so_gh_pr_files, which reads a diff too big for GitHub from this checkout).
gh_pr_files() { so_gh_pr_files "${pr_ref%#*}" "$pr" . "$remote"; }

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

# mirror_of OWNER/REPO: HOST/OWNER/REPO of the Forgejo pull mirror the project map names for that GitHub
# repo (its tracker's forgejo_mirror, on forges.forgejo); rc 1 when it names none. A new key, since a
# tracker's forgejo slug marks the repo Forgejo-canonical (so_mapped_repos).
mirror_of() {
  jq -er --arg r "$1" '(.forges.forgejo // "") as $h | select($h != "")
    | first((.trackers // {})[] | objects | select((.github // "" | ascii_downcase) == ($r | ascii_downcase)) | .forgejo_mirror // empty)
    | "\($h)/\(.)"' "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" 2>/dev/null
}

# mirror_sync: after a GitHub merge, POST mirror-sync on the repo's Forgejo pull mirror (mirror_of), so a
# job that reads the mirror sees the merge now, not at the mirror's next pull, up to 10 minutes on: the
# private repo's queue-doc reads public main there (.dotfiles-private#358 after #5320, ar-8672). The POST
# only queues the pull, so the mirror is read for the merge commit, MIRROR_TRIES times MIRROR_POLL apart.
# The landing is done, so a refusal or a slow pull is a line, never a failure, and a proxy refusal is
# tried once (SO_FORGEJO_GATE_TRIES). Forgejo asks write on the mirror for the POST.
mirror_sync() {
  [ -z "$fj" ] || return 0
  local m out err try=1 SO_FORGEJO_GATE_TRIES=1
  m=$(mirror_of "${pr_ref%#*}") || return 0
  if ! so_forgejo_auth "$m"; then
    out=$SO_FORGEJO_ERR
  else
    err=$(scratch_mktemp) || return 0
    if out=$(so_forgejo_get "$m" mirror-sync -X POST 2>"$err"); then
      rm -f "$err"
      until so_forgejo_get "$m" "git/commits/$merged" >/dev/null 2>&1; do
        if [ "$try" -ge "$MIRROR_TRIES" ]; then
          echo "mirror: asked $m to sync, and it still lacks ${merged:0:8} after $(((MIRROR_TRIES - 1) * MIRROR_POLL))s; a job that reads it may see the old $base"
          return 0
        fi
        sleep "$MIRROR_POLL"
        try=$((try + 1))
      done
      echo "mirror: $m has ${merged:0:8}"
      return 0
    fi
    # Forgejo's reason is .message in the body; a refusal before Forgejo (no answer, the proxy) is curl's or so_forgejo_get's last stderr line.
    out=$(jq -r '.message // empty' <<<"$out" 2>/dev/null) || out=''
    [ -n "$out" ] || out=$(lastline "$(<"$err")")
    rm -f "$err"
  fi
  echo "mirror: $m not synced (${out:-no answer}); it pulls on its own interval"
}

# PR_UNIQUE_JQ: a PR list with each PR once, first kept (a PR found under two owners, or in either case), in order.
PR_UNIQUE_JQ='reduce .[] as $p ([]; if any(.[]; .forge == $p.forge and .number == $p.number and ((.repository.nameWithOwner // "") | ascii_downcase) == (($p.repository.nameWithOwner // "") | ascii_downcase)) then . else . + [$p] end)'

# pr_open_naming ITEM [OWNER]: the open PRs of the PR's owner whose body may name ITEM, as gh's JSON (number,
# repository, body, forge: gh or fj), from GitHub's body search and from every open PR of that owner on
# Forgejo (fj_open_prs) whenever SO_FORGEJO_HOSTS lists a host, on a landing from either forge. Why: the
# private repo moved to Forgejo, and public #4351 closed ar-7141 while private #103 naming it was open
# (2026-12-01, ar-646); the mirror case, a Forgejo landing that never searched GitHub, closed ar-7188 on
# private #106 while public #4357 stayed open (2026-12-01, ar-7279). OWNER, when given, is searched in place of
# the PR's own, on Forgejo only (GitHub has no such owner to search): the private repo is the Forgejo user's, not the org the public repo moved to (2026-12-08, ar-8123:
# the org's search listed no private PR, so the overlay gate refused a head whose private PR was open).
# With no OWNER, a landing in either dotfiles repo also searches its pair's owner on the pair's forge (pr_pair_owner):
# the public repo's GitHub org and the private repo's Forgejo user are two names, so the PR's own owner never
# listed the other half (2026-12-08, ar-8414: .dotfiles#5212 and #5221 closed merry-wondering-gizmo P4 and P6
# while private #332 and #333 were open).
pr_open_naming() {
  local gh_hits fj_hits out o fj_owners=("${2:-${pr_ref%%/*}}")
  [ -z "${2:-}" ] && fj_owners+=("$(pr_pair_owner "${OVERLAY_PRIVATE:-$PRIV}" fj)")
  gh_hits='[]'
  for o in $(pr_gh_owners "${2:-}"); do
    out=$(gh_open_prs "$o" --match body --limit 100 --json number,repository,body -- "Item: $1") ||
      { printf '%s' "$out"; return 1; }
    gh_hits=$(jq -cs 'add // []' <<<"$gh_hits$out" 2>&1) || { printf '%s' "$gh_hits"; return 1; }
  done
  fj_hits='[]'
  for o in $(printf '%s\n' "${fj_owners[@]}" | awk 'NF && !seen[tolower($0)]++'); do
    out=$(fj_open_prs "$o") || { printf '%s' "$out"; return 1; }
    fj_hits=$(jq -cs 'add // []' <<<"$fj_hits$out" 2>&1) || { printf '%s' "$fj_hits"; return 1; }
  done
  jq -s '((.[0] | map(. + {forge: "gh"})) + (.[1] | map(. + {forge: "fj"}))) | '"$PR_UNIQUE_JQ"'' <<<"$gh_hits$fj_hits" 2>&1
}

# pr_gh_owners [OWNER]: the GitHub owners to search, one a line, each once: the PR's own, then a dotfiles landing's pair
# (pr_pair_owner of the public checkout); none when OWNER is given, since an overlay search is Forgejo only.
# pr_open_naming and pr_open_listed share it, so the two never search different owners.
pr_gh_owners() {
  [ -z "${1:-}" ] || return 0
  printf '%s\n' "${pr_ref%%/*}" "$(pr_pair_owner "$PUB" gh)" | awk 'NF && !seen[tolower($0)]++'
}

# pr_pair_owner DIR FORGE: the owner of DIR's origin when this PR is in a dotfiles repo (.dotfiles or .dotfiles-private,
# whichever org or user holds it today), the half the PR's own owner does not name; nothing for any other repo.
pr_pair_owner() {
  case "${pr_ref%#*}" in */.dotfiles | */.dotfiles-private) checkout_origin_owner "$1" "$2" ;; esac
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

# pr_open_listed HITS: every open PR of the owner and, on a dotfiles landing, of its pair's owner (pr_gh_owners), in
# pr_open_naming's shape: GitHub's in one search per owner with no body query, beside the Forgejo ones HITS
# (pr_open_naming's list, which already holds the pair's Forgejo owner) already holds whole. plan_pr_gate asks for
# it only when the item's plan names a PR. A list OPEN_PRS_MAX long may be cut short, so it refuses. Why: it listed only
# the PR's own owner, so a private landing's plan naming an open public PR in the GitHub org never saw it (2026-12-08,
# ar-8465, the ar-8414 review). The second search per owner is deliberate (pr_open_naming's is a body search that cannot
# list a PR with no Item: line); a pair owner the token cannot search refuses the landing, as the first pass does.
OPEN_PRS_MAX=1000 # the most results one GitHub search returns
pr_open_listed() {
  local gh_all='[]' out o
  for o in $(pr_gh_owners); do
    out=$(gh_open_prs "$o" --limit "$OPEN_PRS_MAX" --json number,repository,body) || { printf '%s' "$out"; return 1; }
    [ "$(jq length <<<"$out" 2>/dev/null)" != "$OPEN_PRS_MAX" ] ||
      { echo "GitHub lists $OPEN_PRS_MAX or more open PRs for $o, more than one search returns"; return 1; }
    gh_all=$(jq -cs 'add // []' <<<"$gh_all$out" 2>&1) || { printf '%s' "$gh_all"; return 1; }
  done
  jq -s '((.[0] | map(. + {forge: "gh"})) + (.[1] | map(select(.forge == "fj")))) | '"$PR_UNIQUE_JQ"'' <<<"$gh_all$1" 2>&1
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
# A live read that fails while the forgejo hold stands for the item (PAIR_HOLD, the fleet's word that the forge is down)
# falls back to the PR store's last snapshot (fj_store_open_prs), so a landing goes through while Forgejo is down. With
# no hold it fails as before: a missing token or this machine's network is a fault to fix, and the forge, up for
# everyone else, may hold a PR opened since the snapshot.
fj_open_prs() {
  local live
  live=$(fj_open_prs_live "$1") && { printf '%s' "$live"; return 0; }
  held_for_item "$PAIR_HOLD" || { printf '%s' "$live"; return 1; }
  fj_store_open_prs "$1" "$(lastline "$live")"
}

# fj_store_open_prs OWNER WHY: OWNER's open PRs in each Forgejo repo the PR store syncs, in fj_open_prs's shape, from the
# store's last snapshot (schedules-sync prs --stale-ok), each body the store's first Item: line, as first_item reads a
# body. WHY is the failed live read; stderr says the store answered for it and how old the snapshot is. While Forgejo
# is down nothing can open a PR on it, so the snapshot lags only by what changed since the store's last good sync (its
# passes run every 10 minutes; --stale-ok refuses once none has run in 30, as its rows would then predate the outage by
# however long the store was stopped). One of OWNER's repos with no store file, or a store that cannot be read, fails
# with WHY first, and the caller refuses as before. An OWNER none of whose repos the store syncs reads none open. Why: a public dotfiles landing stopped at this read
# whenever the private forge was down; #5973 made the overlay gate read its cached main, and this read had no cache
# (ar-9975, from ar-9726).
fj_store_open_prs() {
  local out err rc=0 gone aged rows
  err=$(scratch_mktemp) || { echo "$2; the PR store was not read: no scratch file"; return 1; }
  out=$("${SCHEDULES_SYNC:-schedules-sync}" prs all --state open --stale-ok --by-repo 2>"$err") || rc=$?
  # stderr names a repo per line, "<host>/<owner>/<repo>: ...": one of OWNER's not read fails, one read stale is said.
  gone=$(awk -v o="${1,,}" '{ n = tolower($1); sub(/:$/, "", n) } split(n, p, "/") == 3 && p[2] == o && !/\(--stale-ok\)$/' "$err")
  aged=$(awk -v o="${1,,}" '{ n = tolower($1); sub(/:$/, "", n) } split(n, p, "/") == 3 && p[2] == o && /\(--stale-ok\)$/' "$err")
  # No answer is no snapshot, never an empty one.
  if [ "$rc" -gt 1 ] || [ -z "$out" ]; then
    gone=${gone:-$(lastline "$(<"$err")")}
    gone=${gone:-schedules-sync prs exited $rc with no answer}
  fi
  rm -f "$err"
  [ -z "$gone" ] || { echo "$2; the PR store cannot stand in for it: $(lastline "$gone")"; return 1; }
  # bounded: the store's open PRs, one row each
  rows=$(jq -c --arg o "${1,,}" 'if type != "object" then error("not a repo map") else [to_entries[].value[]
    | select(.forge == "forgejo" and ((.repo | split("/"))[1] // "" | ascii_downcase) == $o)
    | {number, repository: {nameWithOwner: (.repo | split("/")[1:] | join("/"))},
       body: (((.items // [])[0] // "") | if . == "" then "" else "Item: " + . end)}] end' <<<"$out" 2>&1) ||
    { echo "$2; the PR store cannot stand in for it: schedules-sync prs: $(lastline "$rows")"; return 1; }
  echo "agent-land: $2; read $1's open Forgejo PRs from the PR store's last snapshot instead${aged:+ (${aged//$'\n'/; })}" >&2
  printf '%s' "$rows"
}

# fj_open_prs_live OWNER: fj_open_prs's read of Forgejo itself.
fj_open_prs_live() {
  local host hosts out rows all='' page=1
  host=${fj%%/*}
  if [ -z "$host" ]; then hosts=$(so_forgejo_hosts) || { echo "the Forgejo host list could not be read (fleet-forge, above)"; return 1; }; read -r host _ <<<"$hosts"; fi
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
    # timeout runs the gh on PATH, not the gh() above, so it leaves a reaped cwd itself.
    out=$(off_reaped timeout "$left" gh pr checks "$pr" "${R[@]}" 2>&1) || rc=$?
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
# Reading the rules takes repo admin, which a fleet token lacks (a 403 on home-config, ar-10593), so
# an unread rule falls back to BASE's own branch read: its enable_status_check gives required, and
# strict is no, since Forgejo's merge itself refuses a head block_on_outdated_branch finds behind.
pr_branch_policy() {
  local repo=$1 base=$2 out
  if [ -n "$fj" ]; then
    if out=$(so_forgejo_get "$fj" branch_protections 2>/dev/null); then
      ! jq -e --arg b "$base" 'any(.[]; .rule_name == $b and .enable_status_check)' <<<"$out" >/dev/null 2>&1 || required=yes
      jq -e --arg b "$base" 'any(.[]; .rule_name == $b and .block_on_outdated_branch)' <<<"$out" >/dev/null 2>&1 || strict=no
      return 0
    fi
    out=$(so_forgejo_get "$fj" "branches/$base" 2>/dev/null) || return 0
    ! jq -e '.enable_status_check == true' <<<"$out" >/dev/null 2>&1 || required=yes
    strict=no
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
