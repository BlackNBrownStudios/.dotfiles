# shellcheck shell=bash
# agent-land lib/forge.sh: The forge adapter: every call that differs between GitHub (gh) and Forgejo. The gh wrappers (gh, gh_read) with their network retry, the PR reads and writes (fj_detect, fj_send, pr_view, pr_edit_body, pr_files, commit statuses, branch protection, the mirror sync: wrappers over `agent-land store` ops, fleet src/land/pr.rs), the merge and the merge queue (queue_op: `agent-land store pr-merge` and its kin, fleet src/land/queue.rs), whether .github/workflows runs, the cross-repo PR search (`agent-land store open-prs-*`), and the check reads and waits. A step outside this file asks it for the fact; what it keeps outside is landing policy that differs by forge (the Forgejo catch-up bound, the checkout's own repo), not a forge call.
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

# The PR reads and writes below are `agent-land store` ops (fleet src/land/pr.rs, which keeps each one's why); each
# function is the bash name its callers use. forge_env OP ARGS...: the op with the forge settings it reads exported, as
# fleet_forge does. forge_store: the same with the held token on stdin, a pipe, never an argument (bash before 5.1
# writes a here-string to a temp file). pr_op OP ARGS...: forge_store with the landing's PR.
forge_env() (
  export SO_FORGEJO_HOSTS AGENTCTL_CONF_DIR FORGE_STATE_DIR SO_CURL SO_RBW SO_FORGEJO_ENTRY SO_FORGEJO_GATE_WAIT SO_FORGEJO_GATE_TRIES SCHEDULES_SYNC SO_PROJECT_MAP
  land_store "$@"
)
forge_store() { forge_env "$@" < <(printf '%s\n' "${SO_FORGEJO_TOKEN-}"); }
pr_op() { forge_store "$1" --pr "${pr-}" --repo "${R[1]-}" --fj "${fj-}" --pr-ref "${pr_ref-}" -- "${@:2}"; }
# queue_op OP ARGS...: a merge queue op (pr-merge, pr-queue-wait, pr-dequeue, pr-queued-id, queue-stall-stamp) of
# fleet src/land/queue.rs, whose doc keeps each one's why, with the landing's PR and base.
queue_op() { forge_store "$1" --pr "${pr-}" --repo "${R[1]-}" --fj "${fj-}" --pr-ref "${pr_ref-}" --base "${base-}" "${@:2}"; }

# fj_detect: remote, fj, api and forge for a checkout that lands on Forgejo; nothing for GitHub; die with the line
# saying why for a Forgejo-canonical checkout with no remote on a listed host.
fj_detect() {
  local r
  r=$(forge_env fj-detect) || die "$r"
  [ -z "$r" ] || { remote=${r%% *} fj=${r#* } api=Forgejo forge=Forgejo; }
}

# fj_send METHOD PATH JSON: one authed write to the PR's Forgejo repo; a refusal ends stderr with Forgejo's reason.
fj_send() { pr_op fj-send "$@"; }

# pr_view FIELDS JQ: `gh pr view --json FIELDS -q JQ`; on Forgejo the API's PR in gh's field names.
pr_view() { pr_op pr-view "$@"; }

# pr_edit_body: stdin becomes the PR body (after the held token's line).
pr_edit_body() {
  { printf '%s\n' "${SO_FORGEJO_TOKEN-}"; cat; } |
    forge_env pr-edit-body --pr "$pr" --repo "${R[1]-}" --fj "${fj-}" --pr-ref "${pr_ref-}"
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

# pr_files: the PR's changed paths, one a line, a rename's old path too. GitHub: so_gh_pr_files, which reads a diff
# too big for GitHub from this checkout.
pr_files() {
  [ -n "$fj" ] || { so_gh_pr_files "${pr_ref%#*}" "$pr" . "$remote"; return; }
  pr_op pr-files
}

# pr_statuses SHA: the commit's statuses as one JSON array, every page.
pr_statuses() { pr_op pr-statuses "$@"; }

# pr_post_status SHA STATE CONTEXT DESCRIPTION: one commit status on SHA; a refusal ends stderr with the forge's reason.
pr_post_status() { pr_op pr-post-status "$@"; }

# mirror_of OWNER/REPO: HOST/OWNER/REPO of the Forgejo pull mirror the project map names for that GitHub repo; rc 1
# when it names none.
mirror_of() { forge_env mirror-of -- "$1"; }

# mirror_sync: after a GitHub merge, ask the repo's Forgejo pull mirror to sync and read it for the merge commit,
# MIRROR_TRIES times MIRROR_POLL apart; the line saying how it went, never a failure.
mirror_sync() {
  [ -n "$fj" ] || forge_store mirror-sync --tries "$MIRROR_TRIES" --poll "$MIRROR_POLL" -- "${pr_ref%#*}" "$merged" "$base"
}

# pr_open_store OP ARGS...: the open-PR search a full landing's gates run, as `agent-land store` ops (fleet
# src/land/open_prs.rs, which keeps each step's why): GitHub's search of the PR's owner and a dotfiles landing's pair,
# every open Forgejo PR of the owner through agent-core's client, each PR once in gh's JSON shape plus forge (gh or
# fj); exit 1 with the line saying why not.
pr_open_store() { forge_env "$1" --pr-ref "$pr_ref" --fj "${fj-}" --pub "$PUB" --priv "${OVERLAY_PRIVATE:-$PRIV}" "${@:2}"; }

# pr_open_naming ITEM [OWNER]: the open PRs whose body may name ITEM (op open-prs-naming; OWNER searches that Forgejo
# owner alone, ar-8123). A failed read re-runs with --store-ok only while the forgejo hold stands for this item
# (held_for_item), so the PR store's snapshot stands in for a Forgejo that is down (ar-9975); that re-run repeats
# the GitHub searches, a cost paid only in an outage. The held token goes on stdin, a pipe, never an argument.
pr_open_naming() {
  local out
  out=$(pr_open_store open-prs-naming ${2:+--owner "$2"} -- "$1" < <(printf '%s\n' "${SO_FORGEJO_TOKEN-}")) &&
    { printf '%s' "$out"; return 0; }
  held_for_item "$PAIR_HOLD" || { printf '%s' "$out"; return 1; }
  pr_open_store open-prs-naming --store-ok ${2:+--owner "$2"} -- "$1" < <(printf '%s\n' "${SO_FORGEJO_TOKEN-}")
}

# pr_open_listed HITS: every open GitHub PR of the owner and a dotfiles landing's pair, beside the Forgejo rows of HITS
# (pr_open_naming's list), for plan_pr_gate (op open-prs-listed; HITS on stdin, past the per-argument limit).
pr_open_listed() { pr_open_store open-prs-listed <<<"$1"; }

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
pr_head_checks() { pr_op pr-head-checks "$@" 2>&1; }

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

# pr_branch_policy REPO BASE: what BASE asks of a head's checks, into strict (a head behind it is refused),
# required (a head with no passing status is refused), required_names (the contexts GitHub names) and queue, each
# as checks_policy leaves it when the read sets none; strict and required start at yes and no. Op branch-policy,
# whose source keeps each forge's read and why.
pr_branch_policy() {
  local k v
  while read -r k v; do
    case $k in strict | required | required_names | queue) printf -v "$k" '%s' "$v" ;; esac
  done < <(pr_op branch-policy "$1" "$2")
}
