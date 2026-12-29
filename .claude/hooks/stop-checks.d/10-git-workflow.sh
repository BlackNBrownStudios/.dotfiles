#!/bin/bash
# Stop check: git workflow completeness.
# Exit codes: 0=pass, 1=warn, 2=block.

set -uo pipefail

git rev-parse --git-dir >/dev/null 2>&1 || exit 0  # not a git repo

BRANCH=$(git branch --show-current 2>/dev/null)
[ -z "$BRANCH" ] && exit 0
[ "$BRANCH" = "main" ] || [ "$BRANCH" = "master" ] && exit 0

# merge_proof_branch: the one reader of a repo's default branch (fleet-states.md Owners).
# shellcheck source=../../../.local/lib/agent-merge-proof.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/agent-merge-proof.sh" || { echo "10-git-workflow: cannot source agent-merge-proof.sh, so the git check did not run" >&2; exit 0; }
# A repo with no remote default branch is measured against its local main.
MAIN_BRANCH="$(merge_proof_branch .)" || MAIN_BRANCH=main
[ "$BRANCH" = "$MAIN_BRANCH" ] && exit 0

FAILED=0
WARN=0

# A turn that ends while this session's own background run (its gate, a test run) is still
# going is not the end of the work: the run's notice wakes the session and that Stop checks
# again (hook_inflight). 2026-10-29..11-05: 205 of the 207 unpushed-commit blocks came mid-run.
# shellcheck source=../../../.local/lib/stop-hook-context.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../.local/lib/stop-hook-context.sh" ||
  { echo "10-git-workflow: cannot source stop-hook-context.sh, so the git check did not run" >&2; exit 0; }
inflight() { hook_inflight "${STOP_SESSION_ID:-}"; }

unpushed() {
  if inflight; then
    echo "$1; a background run of this session is still going, so the next Stop checks again" >&2
    WARN=1
  else
    echo "FAILED: $1" >&2
    FAILED=1
  fi
}

# A queue item's session (fleet-dispatch sets AGENT_QUEUE_ITEM) pushes what each turn committed and
# records `branch: <branch>@<sha>` on its item, so a host lost mid-run loses at most the turn in
# progress: reap re-queues the item from that branch (fleet-dispatch settle_item). A session with no
# item is only asked to push, since a hand session may sit in a repo that is not ours.
ITEM=${AGENT_QUEUE_ITEM:-}
command -v agent-queue >/dev/null 2>&1 || ITEM=''

# lost_fence -- block a session its item names in `lost:`: reap gave its run up (its host stopped
# answering or rebooted, or an OOM kill ended it) and re-queued the item. A peer clone that comes back holds
# the store from before, so lost_fence sync first takes the store's latest (bounded: offline it reads the clone).
lost_fence() {
  local lost
  [ -n "$ITEM" ] && [ -n "${STOP_SESSION_ID:-}" ] || return 0
  [ "${1:-}" != sync ] || timeout 30 store-sync --now >/dev/null 2>&1
  lost=$(agent-queue show "$ITEM" --json 2>/dev/null | jq -r '.lost // ""' 2>/dev/null)
  [[ " $lost " == *" $STOP_SESSION_ID "* ]] || return 0
  echo "FAILED: queue item $ITEM was re-queued: this session's run on ${lost%% *} was given up for lost (no answer, a reboot or an OOM kill): do not push, open a PR or land; wind down without auto" >&2
  exit 2
}

# git_unattended <git args> -- git with nobody there to answer: a password, passphrase or host-key prompt
# fails at once, and a dead network ends the push long before the check limit: over ssh one that never opens
# or stops answering in about 60 s, over https one that moves no byte in 60 s and one that never opens when
# the kernel gives up on it (about 2 minutes; git has no setting for it). None of it counts a pre-push's
# time. The ssh program is the one git would pick, in git's own order.
# measured: a connect to github.com took at most 0.8 s over ssh and 0.05 s over https (30 each, 2026-12-22, ar-11360)
git_unattended() {
  local ssh
  ssh=${GIT_SSH_COMMAND:-$(git config core.sshCommand || printf %q "${GIT_SSH:-ssh}")}
  GIT_TERMINAL_PROMPT=0 GIT_ASKPASS=false \
    GIT_SSH_COMMAND="$ssh -o BatchMode=yes -o ConnectTimeout=60 -o ServerAliveInterval=20 -o ServerAliveCountMax=3" \
    git -c http.lowSpeedLimit=1 -c http.lowSpeedTime=60 "$@"
}

# push_item <remote> <remote branch> <what> -- push HEAD there for the item, and record it on the item.
# A failed push (offline, a moved remote branch, a pre-push that refused) is unpushed work, blocked with
# all git printed: its last line is only "failed to push some refs". The push has no limit of its own, since
# a pre-push takes minutes: pre-stop-checks.sh's CHECK_TIMEOUT is the one limit, and its TERM ends git and is
# noted here, so a push it cut is reported too. The push runs in the background under `wait`, which that TERM
# interrupts: a $(...) would hold the check open for as long as any child of the pre-push holds its output.
push_item() {
  local sha was sv rc=0 cut=''
  lost_fence sync
  trap 'cut=1' TERM
  git_unattended push -q ${4:+-u} "$1" "HEAD:refs/heads/$2" >&2 &
  wait "$!" || rc=$?
  # After a cut the trap stays: `timeout` signals the check and then its group, so a second TERM can follow.
  [ -n "$cut" ] || trap - TERM
  if [ "$rc" -ne 0 ]; then
    # A cut can fall mid-line, and the coordinator reads FAILED only at the start of one.
    [ -z "$cut" ] || echo >&2
    unpushed "$3, and pushing it to $1/$2 failed (git push exit $rc${cut:+, cut by the Stop check time limit after ${SECONDS}s: push it by hand})"
    return
  fi
  echo "Pushed $3 to $1/$2 for queue item $ITEM" >&2
  [ "$1" = origin ] || return 0
  # Read again: a reap that gave this run up during the push gets no record from it. A run that
  # started from `salvage:` carries it forward, so the next start begins from this push, not that one.
  lost_fence
  sha=$(git rev-parse HEAD)
  IFS=$'\t' read -r was sv < <(agent-queue show "$ITEM" --json 2>/dev/null | jq -r '[.branch // "-", .salvage // ""] | @tsv' 2>/dev/null)
  [ "${was:-}" = "$2@$sha" ] ||
    agent-queue set "$ITEM" "branch=$2@$sha" ${sv:+"salvage=$2@$sha"} >/dev/null 2>&1 ||
    echo "Could not record branch $2@$sha on queue item $ITEM" >&2
}

lost_fence

# Only a branch that tracks its own name pushes to its upstream: one cut from origin/main tracks main
# (`git worktree add -b <branch> <dir> origin/main`), and an item's push goes to origin/<branch>, never there.
UPSTREAM=$(git rev-parse --abbrev-ref "@{upstream}" 2>/dev/null)
if [ -z "$UPSTREAM" ]; then
  AHEAD=$(git rev-list "$MAIN_BRANCH"..HEAD --count 2>/dev/null)
  what="Branch '$BRANCH' has $AHEAD unpushed commit(s) with no remote tracking branch"
else
  AHEAD=$(git rev-list "$UPSTREAM"..HEAD --count 2>/dev/null)
  what="Branch '$BRANCH' has $AHEAD unpushed commit(s)"
fi
if [ "${AHEAD:-0}" -gt 0 ] 2>/dev/null; then
  if [ -z "$ITEM" ] || inflight; then
    unpushed "$what"
  elif [ -n "$UPSTREAM" ] && [ "${UPSTREAM#*/}" = "$BRANCH" ]; then
    push_item "${UPSTREAM%%/*}" "$BRANCH" "$what"
  elif git remote get-url origin >/dev/null 2>&1; then
    push_item origin "$BRANCH" "$what" -u
  else
    unpushed "$what"
  fi
fi

# gate: hook-stop-git-workflow
[ $FAILED -eq 1 ] && exit 2
[ $WARN -eq 1 ] && exit 1
exit 0
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: sessions
