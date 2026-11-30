#!/usr/bin/env bash
# worktree.sh - the worktree panel. On PATH as `wt`.
#
# Usage: worktree.sh [verb]
#
# Verbs:
#   new [-c <dir>] [--server <name>] [--detach] [--claude] [--host <worker>] [--base <commit>]
#                     cut a fresh worktree off the repo containing <dir> (default $PWD),
#                     open a tmux session rooted in it, and land there. Reuses the lowest
#                     IDLE agent-N (reapable, see `reap`) before cutting a new one: an idle
#                     one is reset onto the trunk in place, keeping its ignored build caches.
#                     Inside tmux it lands you in the new session AT ONCE; the fetch and
#                     checkout then run in that session's first pane, where you can watch
#                     them (and read any error), and the pane becomes your shell.
#                     The session goes on the agent world (worlds.sh), and you hop there,
#                     whichever world you pressed the key in. --server opens it on that
#                     tmux server instead; --detach opens it without going there. Together
#                     they let a caller with no tmux of its own (fleet-dispatch, from a
#                     timer) start a session. --claude starts Claude in it (`claude-acct
#                     run`, the launcher `cl` uses): the one "new agent for this repo"
#                     that Prefix+p c, Prefix+f ctrl-n and Prefix+g ctrl-n all call.
#                     --host runs the same `new` on a fleet worker over ssh (fleet-hosts.sh),
#                     detached; <dir> is then a path on the worker. --base <commit> cuts
#                     the branch from that commit, not the trunk (fleet-dispatch: a phase
#                     stacked on its dependency's open PR), refused when it is not there
#                     after the fetch.
#                                                                               [Prefix+F]
#   (no verb)         pick a worktree. Enter lands in its session, ctrl-n cuts a new one,
#                     ctrl-x reaps the row under the cursor, ctrl-r reloads. Typed, NOT
#                     bound to a key: Prefix+F cuts a worktree outright rather than
#                     opening anything to choose from.
#   done [<name>]     THE CLEANUP. Kill this worktree's session and reap the worktree, in
#                     one go, safe to run FROM INSIDE that session.          [Prefix+X]
#                     From a Claude session in it, the kill waits for that session's Stop
#                     hook (wind-down arm); otherwise it is a timed job on the tmux server.
#   reap [<path>]     remove one worktree, but ONLY when it is clean, landed (merged or
#                     pushed) and has no live tmux session. Refuses with the reason
#                     otherwise. There is no --force.
#   revive <path> [--branch <b>]
#                     put a reaped worktree back at <path> (directly under $WT_ROOT), on <b>
#                     when it is still here, on its trunk remote or on origin, else on a new branch off the trunk,
#                     so a conversation that ran there can `claude --resume` (agent-ask reopen).
#                     Refuses a path or session name another tree holds now.
#   revive <file.bundle>
#                     put an archived tree back at its old path from its bundle, its
#                     uncommitted work back in the files. The bundle stays.
#   archive <path>    save a HELD tree (nobody in it, work on no remote) to a verified bundle
#                     under ~/.agent/archive/worktrees/<repo>/, uncommitted work included,
#                     then remove it. Refuses a landed or claimed tree. rc 1 kept, 2 failed.
#   bundle-state <file.bundle>
#                     print whether the commits an archive bundle holds have landed: `landed`,
#                     `unlanded<TAB><what><TAB><branch>` (what: n commits, uncommitted work, or both) or `unknown<TAB><why>`, rc 0, 1, 2. The
#                     gc runner deletes an old bundle only on `landed`.
#   gc [<repo>] [-n] [--tsv]
#                     reap every eligible worktree and NAME the ones it kept, one state word
#                     per tree (README: "Worktree states"). With no repo, everything under
#                     $WT_ROOT; with one, that repo's linked worktrees. --tsv prints
#                     state, action, name, path, reason per tree and no total.
#                     An orphan daemon in Library/ does not hold a tree: gc ends it and names its pid.
#   orphans [-n]      end every orphan daemon in a Unity project's Library/ (any path, not
#                     only $WT_ROOT) whose editor is gone, and name each by pid.
#   --list            the rows, TSV. The data behind the picker, split out so it is
#                     assertable without a terminal.
#   preview <path>    the picker's preview pane for one worktree.
#   --help, -h        this text
#
# THE WORKTREE IS THE AGENT. `agent-N` is not a persistent workspace slot; it is the Nth
# worktree alive in this system right now - allocated by `new`, freed by `reap`, and the
# number is reused once it is free. An IDLE slot counts as free: a worktree nobody is in
# (no session, no pane) whose work has landed is recycled in place by `new` rather than
# stepped over, so the highest N tracks how many agents are running, not how many ever ran. That is why nothing here has to teach the other surfaces
# a new concept: `agent-panel` (Prefix+g) already parses a session named `<repo>-agent-N`
# into project + agent number, and it enumerates live tmux panes, which ARE the live
# worktrees.
#
# So the layout is FLAT and the basename carries the identity:
#
#   ~/.worktrees/<repo>-agent-N        directory basename
#              == <repo>-agent-N       tmux session name  (panel_session_name)
#              -> project <repo>       agent-panel render.rs:project_from_path
#              -> label   N:<window>   agent-panel render.rs:short_target
#
# Nesting these under ~/.worktrees/<repo>/ would make the basename `agent-N`, which loses
# the repo and breaks all three at once.
#
# CAVEAT, dotfiles only: stow symlinks point at ~/.dotfiles (~/.local/src/tmux ->
# ../../.dotfiles/.local/src/tmux), so edits made in a dotfiles worktree are NOT deployed.
# You are exercising the repo copy, not the live one. Run scripts by their path inside the
# worktree; do not expect `wt` on PATH to be the one you just edited.

SELF="$(realpath "${BASH_SOURCE[0]}")"
. "${SELF%/*}/panel-lib.sh" || exit 1
. "${SELF%/*}/worlds.sh" || exit 1
# origin-repo.sh (main_checkout, is_linked_checkout), and the one Forgejo client (so_forge_remote, so_forgejo_*).
# shellcheck source=../../lib/session-outcomes.sh
. "${SELF%/*}/../../lib/session-outcomes.sh" || exit 1
# shellcheck source=../../lib/agent-merge-proof.sh
. "${SELF%/*}/../../lib/agent-merge-proof.sh" || exit 1   # merge_proof_branch, for wt_default_branch
# shellcheck source=../../lib/agent-units.sh
. "${SELF%/*}/../../lib/agent-units.sh" || exit 1         # AGENT_PANE_SCOPES, for wt_closed_pane_scopes
. "${SELF%/*}/../../lib/fmt.sh" || exit 1                 # uri_enc, for wt_merged_pr_heads
# shellcheck source=../../../.config/shared-hooks/project-name.sh
. "${PROJECT_NAME_LIB:-${SELF%/*}/../../../.config/shared-hooks/project-name.sh}" || exit 1
# The verbs and helpers, by concern (they read the globals below and are called from the dispatch).
for _part in repo procs state new reap gc; do
  # shellcheck source=/dev/null
  . "${SELF%/*}/worktree/$_part.sh" || exit 1
done
unset _part

WT_ROOT="${WT_ROOT:-$HOME/.worktrees}"
# The command a new session's first window runs. Empty = a plain shell, which is the honest
# default: `new` is a worktree primitive, and what you run in it is your business.
WT_NEW_CMD="${WT_NEW_CMD:-}"
# The tmux server `new --server` targets. Empty = whichever server $TMUX points at. Every
# tmux call in this script goes through the function below, so one setting routes them
# all; a call that names its own server with -L (the cross-server liveness checks) is
# passed through untouched.
WT_SERVER=""
tmux() {
  if [ -n "$WT_SERVER" ] && [ "${1:-}" != -L ]; then
    command tmux -L "$WT_SERVER" "$@"
  else
    command tmux "$@"
  fi
}
# Repo discovery for --list, so the picker sees worktrees of repos that have none under
# $WT_ROOT yet (platform's siblings, for one). Same file the hooks resolve projects through.
WT_PROJECT_MAP="${WT_PROJECT_MAP:-$(project_map_file)}"
# Where the DEFERRED reap reports to. `done` kills the terminal that asked for it, so the
# outcome has nowhere to be printed; a refusal that nobody can read is the same as a silent
# one. Mirrors wind-down's fire.log, for the same reason.
WT_LOG="${WT_LOG:-$HOME/.agent/wt/done.log}"
# Where `new` takes its per-repo lock. Prefix+F runs in the background now, so nothing
# serializes two presses any more; without the lock both pick the same slot.
WT_LOCK_DIR="${WT_LOCK_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/wt}"
# Where a new pane's command waits for the pane to read it (wt_pane_cmd).
WT_CMD_DIR="$WT_LOCK_DIR/cmd"
# agent-queue's store (its AQ_DIR): an active item there that names a tree's session owns it.
WT_QUEUE_DIR="${AGENT_QUEUE_DIR:-$HOME/.agent/queue}"
# Git prints this beside its own hint to unlock, so it is what the reader of a refusal acts on.
WT_HOLD_REASON='held by wt: wt done or wt reap frees it and refuses a live session; do not unlock it or use -f -f'

# ── Repo plumbing ────────────────────────────────────────────────────────────

# wt_is_husk <path> -- true when <path> has no .git and holds nothing but what a tool rewrote
# after the worktree was removed: whole cache dirs (WT_HUSK_CACHES), and a few named files
# (WT_HUSK_FILES) a Unity editor, Claude Code or pnpm writes into a project it still has open.
# Such a dir is no worktree, so nothing git-based ever reaped it, and it pinned its agent-N
# slot for good: 2026-11-03, 15 of them, eight holding a slot number. Anything else in a
# git-less dir may be someone's only copy of their work, so it stays out.
WT_HUSK_CACHES=' Library Logs Temp obj UserSettings node_modules '
WT_HUSK_FILES=' .claude/settings.local.json Packages/manifest.json Packages/packages-lock.json pnpm-lock.yaml '

# ── tmux state ───────────────────────────────────────────────────────────────

# wt_await_exit <pid>... -- wait for pids to exit. The timeout is a guard: the caller looks
# at what is still there afterwards.
WT_SETTLE_SECS="${WT_SETTLE_SECS:-30}"

# ── Eligibility ──────────────────────────────────────────────────────────────

# The one state word gc prints per tree, derived each pass and never stored. The states table
# in .local/src/tmux/README.md names the same words; tests/unit/worktree.bats pins the two.
WT_GC_STATES='landed husk claimed held not-a-worktree'

# ── Rows ─────────────────────────────────────────────────────────────────────

# ── Verbs ────────────────────────────────────────────────────────────────────

# wt_to_agent_world [<session>] -- send this run's sessions to the agent world (`@agents`, lab),
# from whichever world the key was pressed in, or from no tmux at all: every worktree session
# lives there, the human's and the dispatched ones alike, and only main checkouts sit in hub.
# A <session> already live on some server stays there: a second session on the same directory
# would be a second Claude in it. An explicit --server still wins. Inside tmux the client has to
# cross servers too, which WT_HOP tells wt_focus.
WT_HOP=0

# The one ref a bundle carries, in the main repo only while one is written or read back:
# branch/<name> (or detached) at the archive commit, whose tree is the tree's files and whose
# parent is its HEAD. That commit is on no remote, so `--not --remotes` never drops the ref, even
# for a tree whose only work is uncommitted on a pushed HEAD.
WT_ARCHIVE_REFS=refs/wt-archive

# WT_ORPHAN_KEEP -- what a closed pane's scope may hold that is not left over, matched against
# /proc/<pid>/comm: a tmux server started from a pane (its own panes have their own scopes, so
# ending it would end every session on it) and rbw's agent, which holds the unlocked vault that
# every session reads, and the ssh and gpg agents, which hold keys other sessions use.
WT_ORPHAN_KEEP="${WT_ORPHAN_KEEP:-tmux: server|rbw-agent|ssh-agent|gpg-agent}"
WT_SYSTEMCTL="${WT_SYSTEMCTL:-systemctl}"
WT_TMUX="${WT_TMUX:-tmux}"

# WT_KILL_ROUNDS -- how many times a scope with a kept process is read and SIGKILLed by pid: a
# leftover that forks between the read and the kill leaves a child the next round ends.
WT_KILL_ROUNDS="${WT_KILL_ROUNDS:-3}"

# ── Picker ───────────────────────────────────────────────────────────────────

# ── The test seam ────────────────────────────────────────────────────────────
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0

# ── Dispatch ─────────────────────────────────────────────────────────────────
case "${1:-}" in
--list) cmd_list ;;
new)
  shift
  cmd_new "$@"
  ;;
_prepare)
  shift
  cmd_prepare "$@"
  ;;
_run)
  shift
  cmd_run "$@"
  ;;
done)
  shift
  cmd_done "$@"
  ;;
reap)
  shift
  cmd_reap "$@"
  ;;
revive)
  shift
  cmd_revive "$@"
  ;;
archive)
  shift
  cmd_archive "$@"
  ;;
bundle-state)
  shift
  cmd_bundle_state "$@"
  ;;
gc)
  shift
  cmd_gc "$@"
  ;;
orphans)
  shift
  cmd_orphans "$@"
  ;;
preview)
  shift
  cmd_preview "$@"
  ;;
'') cmd_pick ;;
-h | --help) panel_usage ;;
*) panel_die "unknown verb: $1 (try --help)" ;;
esac
