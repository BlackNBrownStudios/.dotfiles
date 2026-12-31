# shellcheck shell=bash
# wt (fleet/src/wt), run as a program. `wt` cuts a worktree per piece of work and reaps it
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
# git is a subprocess but it is not the subject: these drive the wt binary against a real
# throwaway repo under $BATS_TEST_TMPDIR. No daemon, no server, host-safe.
# One file of the setup and fixtures every tests/unit/worktree/*.bats file loads; the old tests/unit/worktree.bats is split by concern so CI shards can spread it.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  load '../../helpers/git_repo'
  sandbox_init basic

  # No global git config exists under the sandbox HOME, so identity comes from the env.
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
  export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

  export WT_ROOT="$SANDBOX/worktrees"
  export WT_PROJECT_MAP="$SANDBOX/no-such-map.json" # discovery off unless a test wants it
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" # never the queue of the session running the suite
  export CLAUDE_ACCT_PARKED_DIR="$SANDBOX/parked" # never this machine's parked ledgers
  export FLEET_HOST=wt-host # the host a queue item names to be this machine's (agent-core wt state reads it)
  mkdir -p "$WT_ROOT"

  # The stub's has-session reports EXISTS by default (wind-down needs that); for a freshly
  # cut worktree the honest answer is "gone", so flip it. One test flips it back, which is
  # how the live-session refusal gets covered.
  : > "$NOTES_FIXTURE/tmux.no-session"
  unset CLAUDE_CODE_SESSION_ID TMUX_PANE # a test run from inside a Claude session must not arm its own

  # Lets a test match a gc line's shape.
  export PANEL_NO_COLOR=1
  export WT_SYSTEMCTL=true # no pane scopes unless a test lists some; never this machine's
  export WT_SRT_MASKS='' # no srt placeholder is exempt unless a test lists masks; never this machine's srt
  ss_stub # the PR store answers nothing (no merged PR) unless a test writes one with merged_in_store
  sandbox_split_tool wt shared # the binary under test, run as `wt <verb>`
  # The bash helpers some tests pin beside it: PANEL_TAB and panel_session_name, main_checkout and host_creds.
  SELF="$REPO_ROOT/.local/src/tmux/panel-lib.sh" # panel-lib reads its caller's path; no tmux script is the caller now
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/src/tmux/panel-lib.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
}

# merged_in_store <head oid> [store key] [state] -- the PR store holds PR 7 from feat/x with that head, MERGED
# unless [state] says otherwise, under [store key] (default me/repo, the squash candidate's GitHub origin).
merged_in_store() {
  local key="${2:-me/repo}"
  ss_answer "prs.${key//\//_}.out" "$(printf '[{"number":7,"branch":"feat/x","state":"%s","head_sha":"%s"}]' "${3:-MERGED}" "$1")"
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

# live_session <name> -- tmux answers that this one session is live, on has-session and list-sessions.
live_session() { rm -f "$NOTES_FIXTURE/tmux.no-session"; printf '%s\n' "$1" > "$NOTES_FIXTURE/tmux.sessions"; }

# live_server <name> -- a second tmux server named <name> is up beside this one: its socket, and a session list
# for it (tmux.sessions.<name>, empty unless the test writes one), so agent-core finds it the way it finds a real one.
live_server() {
  mkdir -p "$TMUX_TMPDIR/tmux-$(id -u)"
  [ -S "$TMUX_TMPDIR/tmux-$(id -u)/$1" ] || unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/$1"
  [ -f "$NOTES_FIXTURE/tmux.sessions.$1" ] || : > "$NOTES_FIXTURE/tmux.sessions.$1"
}

# wt_answer <verbs> <rc> [log] -- `agent-core wt <verb>`, for each verb of a `|` list, exits <rc> with no output
# (appending the path it was asked about to <log> when given); every other call runs the real front. A bash
# function override cannot reach a Rust verb, so a test that fixes a verdict says it here.
wt_answer() {
  local real="$SANDBOX/src/target/release/agent-core"
  cat > "$SANDBOX/bin/agent-core" <<SH
#!/bin/sh
if [ "\$1" = wt ]; then
  case "\$2" in
    $1) [ -z "${3:-}" ] || printf '%s\n' "\$3" >> "${3:-}"; exit $2 ;;
  esac
fi
exec "$real" "\$@"
SH
  chmod +x "$SANDBOX/bin/agent-core"
}
