# shellcheck shell=bash
# park-ci.sh - a park's PR and CI: the pr park's open-PR check, and cancel-ci, which cancels a
# stopped session's unstarted CI runs. Sourced by claude-acct, whose ledger_get, audit_append and
# $PARKED it uses; split out because claude-acct is at its file cap (shape-grow).

# shellcheck source=../../lib/agent-merge-proof.sh
. "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../lib/agent-merge-proof.sh"   # merge_proof_branch: cancel-ci's default branch

# pr_park_ok <verb> <why> <pr> [cancel-ci] -- a pr park names the PR it waits on, and only a pr park does;
# that PR must be open now, read from the PR store like every other PR reader (never a live gh call).
# --cancel-ci is a park's, never a pr park's, which waits on those runs. rc 2 for a bad call, 1 for a PR that is not open.
pr_park_ok() {
    if [[ -n "${4:-}" && ( "$1" != park || "$2" == pr ) ]]; then echo "claude-acct: $1: --cancel-ci is for a park that is not a pr park (a pr park waits on its runs)" >&2; return 2; fi
    if [[ "$2" == pr && -z "$3" ]]; then echo "claude-acct: $1: --why pr needs --pr <owner>/<repo>#<N>" >&2; return 2; fi
    if [[ -n "$3" && "$2" != pr ]]; then echo "claude-acct: $1: --pr goes with --why pr" >&2; return 2; fi
    [[ -z "$3" ]] || verb="$1" pr_open "$3"
}

# shellcheck disable=SC2154  # $verb is the caller's (park_flow, or pr_park_ok's verb=)
# pr_open <owner/repo#N> -- succeeds when the PR store (`schedules-sync prs`, the one reader of it) holds
# that PR open. Else says why on stderr and fails: closed or merged, not in the store, or the store
# cannot answer (stale). A repo the store lists under a Forgejo host is found through `prs all`.
pr_open() {
    local repo="${1%#*}" n="${1##*#}" rows rc=0
    rows=$(schedules-sync prs "$repo" --state open 2>/dev/null) || rc=$?
    # prs all prints the rest when one repo is stale (exit 1), so its rows count whatever it exits with
    if ((rc == 3)); then rows=$(schedules-sync prs all --state open 2>/dev/null) || :; rc=0; fi
    if ((rc != 0)) || [[ -z "$rows" ]]; then
        echo "claude-acct: $verb: cannot tell whether $1 is open: the PR store has no answer for $repo (schedules-sync prs)" >&2; return 1
    fi
    # bounded: a number (epoch seconds, count or limit), not a collection
    jq -e --argjson n "$n" --arg r "${repo,,}" 'any(.[]; .number == $n and ((.repo // "" | ascii_downcase) | (. == $r or endswith("/" + $r))))' <<< "$rows" > /dev/null ||
        { echo "claude-acct: $verb: $1 is not open in the PR store (closed, merged, absent, or its repo stale): there is nothing to wait on" >&2; return 1; }
}

# park_cancel_ci <ledger> -- cancel the parked session's own CI runs that no job has started: the
# runs of its worktree branch on GitHub (a worktree under $WT_ROOT, so never a shared checkout's
# branch), never the default branch, never a run with a started job, never a pr park's (it waits on
# those runs). Each cancelled id goes on the ledger's ci_cancelled line and the audit log; a run it
# could not read or cancel makes it fail, naming each. A stopped session's queued runs held the pool
# for work the human halted, and the lander deny (gh-workflows, ci.md) left the stop with no way to
# clear them (ar-6734).
park_cancel_ci() {
    local f="$1" key cwd why branch url slug def ids="" st id busy done_ids=() failed=0 root="${WT_ROOT:-$HOME/.worktrees}"
    key="${f##*/}"; cwd=$(ledger_get "$f" cwd); why=$(ledger_get "$f" why)
    [[ "$why" != pr ]] || { echo "claude-acct: cancel-ci $key: a pr park waits on its runs; kept them"; return 0; }
    [[ -d "$cwd" ]] || { echo "claude-acct: cancel-ci $key: its worktree $cwd is gone; nothing to read" >&2; return 1; }
    [[ "$cwd" == "$root"/* ]] || { echo "claude-acct: cancel-ci $key: $cwd is not a worktree under $root, so its branch may be another session's; nothing cancelled"; return 0; }
    branch=$(git -C "$cwd" symbolic-ref --short -q HEAD) || { echo "claude-acct: cancel-ci $key: $cwd is on no branch; nothing cancelled"; return 0; }
    url=$(git -C "$cwd" remote get-url origin 2>/dev/null)
    [[ "$url" =~ github\.com[:/]([^/]+/[^/]+)$ ]] || { echo "claude-acct: cancel-ci $key: origin is not GitHub (${url:-none}); nothing cancelled"; return 0; }
    slug="${BASH_REMATCH[1]%.git}"
    def=$(merge_proof_branch "$cwd") || { echo "claude-acct: cancel-ci $key: cannot tell $slug's default branch; nothing cancelled"; return 0; }
    if [[ "$branch" == "$def" || "$branch" == main || "$branch" == master ]]; then
        echo "claude-acct: cancel-ci $key: $branch is the default branch; its runs are never cancelled"; return 0
    fi
    # Filtered by status on GitHub, so completed runs never crowd a queued one out of the page.
    for st in queued waiting pending requested; do
        ids+=$(gh run list -R "$slug" --branch "$branch" --status "$st" --limit 100 --json databaseId -q '.[].databaseId' 2>/dev/null)$'\n' ||
            { echo "claude-acct: cancel-ci $key: cannot list $slug $st runs on $branch" >&2; return 1; }
    done
    for id in $ids; do
        busy=$(gh api "repos/$slug/actions/runs/$id/jobs" --paginate \
            -q '[.jobs[] | select(.status != "queued" and .status != "waiting" and .status != "pending")] | length' 2>/dev/null) ||
            { echo "claude-acct: cancel-ci $key: run $id's jobs are unreadable; kept it" >&2; ((failed++)); continue; }
        [[ "$(awk "{ n += \$1 } END { print n + 0 }" <<< "$busy")" == 0 ]] || { echo "claude-acct: cancel-ci $key: run $id has a started job; kept it"; continue; }
        gh run cancel "$id" -R "$slug" > /dev/null 2>&1 || { echo "claude-acct: cancel-ci $key: gh run cancel $id -R $slug failed; it is still queued" >&2; ((failed++)); continue; }
        done_ids+=("$id")
    done
    if ((${#done_ids[@]})); then
        local list; list=$(IFS=,; echo "${done_ids[*]}")
        # An unpark may have resumed it since (its ledger gone): the audit line keeps the record.
        [[ -f "$f" ]] && sed -i '/^ci_cancelled=/d' "$f" && echo "ci_cancelled=$list" >> "$f"
        audit_append "${PWD##*/}" park.ci_cancelled "$key" ok "cancelled unstarted runs $list on $slug $branch"
        echo "claude-acct: cancel-ci $key: cancelled ${#done_ids[@]} unstarted run(s) on $slug $branch: $list"
    elif ((failed == 0)); then
        echo "claude-acct: cancel-ci $key: no unstarted run on $slug $branch"
    fi
    ((failed == 0)) || { echo "claude-acct: cancel-ci $key: $failed run(s) not cancelled (above); claude-acct cancel-ci $key retries" >&2; return 1; }
}

# cmd_cancel_ci <key>|--all -- park_cancel_ci for one ledger, or for every human park (--all): a
# preempt, budget or load park resumes onto its runs, and a pr park waits on them.
cmd_cancel_ci() {
    local f rc=0
    case "${1:-}" in
        "") echo "claude-acct: cancel-ci: name a parked key, or --all" >&2; return 2 ;;
        --all) for f in "$PARKED"/*; do
                   [[ -f "$f" ]] || continue
                   [[ "$(ledger_get "$f" why)" == human ]] || { echo "claude-acct: cancel-ci ${f##*/}: why=$(ledger_get "$f" why) resumes onto its runs; kept (name it to cancel)"; continue; }
                   park_cancel_ci "$f" || rc=1
               done; return "$rc" ;;
        *) [[ -f "$PARKED/$1" ]] || { echo "claude-acct: cancel-ci: $1 is not parked (no $PARKED/$1)" >&2; return 1; }
           park_cancel_ci "$PARKED/$1" ;;
    esac
}
