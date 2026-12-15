# shellcheck shell=bash
# worktree.sh -- the functions, sourced. `wt` cuts a worktree per piece of work and reaps it
# when the work has landed, so the two questions worth pinning here are:
#
#   1. what does a worktree get CALLED (the basename is the identity three other surfaces
#      parse: sessionizer's session name, agent-panel's project_from_path and short_target)
#   2. when is one SAFE TO DELETE
#
# The second is the whole reason this panel exists rather than a two-line alias. Cheap
# creation without a reaper is how ~/dev/bnb/platform reached 35 worktrees; a reaper that
# cannot refuse is worse than none at all, because it deletes work. So every eligibility
# test here is written as a REFUSAL first -- the passing case is the easy half.
#
# git is a subprocess but it is not the subject: these are sourced functions driven against
# a real throwaway repo under $BATS_TEST_TMPDIR. No daemon, no server, host-safe.
# One file of the setup and fixtures every tests/unit/worktree/*.bats file loads; the old tests/unit/worktree.bats is split by concern so CI shards can spread it.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic

  # No global git config exists under the sandbox HOME, so identity comes from the env.
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
  export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

  export WT_ROOT="$SANDBOX/worktrees"
  export WT_PROJECT_MAP="$SANDBOX/no-such-map.json" # discovery off unless a test wants it
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" # never the queue of the session running the suite
  mkdir -p "$WT_ROOT"

  # The stub's has-session reports EXISTS by default (wind-down needs that); for a freshly
  # cut worktree the honest answer is "gone", so flip it. One test flips it back, which is
  # how the live-session refusal gets covered.
  : > "$NOTES_FIXTURE/tmux.no-session"
  unset CLAUDE_CODE_SESSION_ID TMUX_PANE # a test run from inside a Claude session must not arm its own

  # Read at source time; lets a test match a gc line's shape.
  export PANEL_NO_COLOR=1
  export WT_SYSTEMCTL=true # no pane scopes unless a test lists some; never this machine's
  export WT_SRT_MASKS='' # no srt placeholder is exempt unless a test lists masks; never this machine's srt
  ss_stub # the PR store answers nothing (no merged PR) unless a test writes one with merged_in_store
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/src/tmux/worktree.sh"
}

# merged_in_store <head oid> [store key] [state] -- the PR store holds PR 7 from feat/x with that head, MERGED
# unless [state] says otherwise, under [store key] (default me/repo, the squash candidate's GitHub origin).
merged_in_store() {
  local key="${2:-me/repo}"
  ss_answer "prs.${key//\//_}.out" "$(printf '[{"number":7,"branch":"feat/x","state":"%s","head_sha":"%s"}]' "${3:-MERGED}" "$1")"
}

# A repo with a real origin, so `origin/main`, upstreams and push all behave normally.
make_repo() {
  ORIGIN="$SANDBOX/origin.git"
  MAIN="$SANDBOX/repo"
  git init --quiet --bare -b main "$ORIGIN"
  git init --quiet -b main "$MAIN"
  printf 'seed\n' > "$MAIN/file.txt"
  git -C "$MAIN" add file.txt
  git -C "$MAIN" commit --quiet -m seed
  git -C "$MAIN" remote add origin "$ORIGIN"
  git -C "$MAIN" push --quiet -u origin main
  export ORIGIN MAIN
}

# ── Submodules: a stale pointer is not work ──────────────────────────────────

# make_repo, plus a submodule `sub` whose origin has commits c1 and c2. The trunk records c1,
# then c2. agent-1 is cut at c1, initialised, then moved onto the trunk WITHOUT a submodule
# update -- exactly how a recycled unity-core-playground slot ends up: HEAD records c2, the
# checkout still sits on c1, and status reports ` M sub`.
make_drifted_submodule() {
  make_repo
  # file:// submodules are refused by default since git 2.38.1; this sandbox is all local.
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=protocol.file.allow GIT_CONFIG_VALUE_0=always
  SUBORIGIN="$SANDBOX/sub.git"
  git init --quiet --bare -b main "$SUBORIGIN"
  git clone --quiet "$SUBORIGIN" "$SANDBOX/subwork" 2>/dev/null
  git -C "$SANDBOX/subwork" commit --quiet --allow-empty -m c1
  C1=$(git -C "$SANDBOX/subwork" rev-parse HEAD)
  # `make_drifted_submodule lfs`: c2 also brings an LFS-tracked file, so moving onto it runs
  # the smudge filter.
  if [ "${1:-}" = lfs ]; then
    echo '*.bin filter=lfs' >"$SANDBOX/subwork/.gitattributes"
    echo payload >"$SANDBOX/subwork/a.bin"
    git -C "$SANDBOX/subwork" -c filter.lfs.clean=cat add .gitattributes a.bin
  fi
  git -C "$SANDBOX/subwork" commit --quiet --allow-empty -m c2
  C2=$(git -C "$SANDBOX/subwork" rev-parse HEAD)
  git -C "$SANDBOX/subwork" push --quiet origin main

  git -C "$MAIN" submodule add --quiet "$SUBORIGIN" sub
  git -C "$MAIN/sub" checkout --quiet "$C1"
  git -C "$MAIN" add sub
  git -C "$MAIN" commit --quiet -m 'sub at c1'
  git -C "$MAIN" push --quiet origin main

  WT="$WT_ROOT/platform-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  git -C "$WT" submodule update --init --quiet

  git -C "$MAIN/sub" checkout --quiet "$C2"
  git -C "$MAIN" commit --quiet -am 'sub at c2'
  git -C "$MAIN" push --quiet origin main
  git -C "$WT" fetch --quiet origin
  git -C "$WT" merge --quiet --ff-only origin/main
  export SUBORIGIN C1 C2 WT
}

# -- reap --after-kill: the deferred reap of done and wind-down --

# a landed worktree whose Library/ is ignored, as in a Unity repo
make_unity_tree() {
  make_repo
  printf 'Library/\n' > "$MAIN/.gitignore"
  git -C "$MAIN" add .gitignore
  git -C "$MAIN" commit --quiet -m ignore
  git -C "$MAIN" push --quiet origin main
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
}
