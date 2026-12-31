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
#                     The session goes on the agent world (`tmux-world agents`), and you hop there,
#                     whichever world you pressed the key in. --server opens it on that
#                     tmux server instead; --detach opens it without going there. Together
#                     they let a caller with no tmux of its own (fleet-dispatch, from a
#                     timer) start a session. --claude starts Claude in it (`claude-acct
#                     run`, the launcher `cl` uses): the one "new agent for this repo"
#                     that Prefix+p c, Prefix+f ctrl-n and Prefix+g ctrl-n all call.
#                     --host runs the same `new` on a fleet worker over ssh (fleet-hosts.sh),
#                     detached; <dir> is then a path on the worker. --base <commit> cuts
#                     the branch from that commit, not the trunk (fleet-dispatch: a validate
#                     item stacked on the open PR it reviews), refused when it is not there
#                     after the fetch, here or on the --host worker.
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
#   archive <path|name>  save a HELD tree (nobody in it, work on no remote) to a verified bundle
#                     under ~/.agent/archive/worktrees/<repo>/ (on this machine only: the store
#                     does not commit bundles), uncommitted work included,
#                     then remove it. Refuses a landed or claimed tree. A bare name is a tree
#                     under $WT_ROOT. rc 1 kept, 2 failed.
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
# origin-repo.sh (main_checkout, is_linked_checkout), and the one Forgejo client (so_forge_remote, so_forgejo_*).
# shellcheck source=../../lib/forge-pr.sh
. "${SELF%/*}/../../lib/forge-pr.sh" || exit 1
# shellcheck source=../../lib/agent-units.sh
. "${SELF%/*}/../../lib/agent-units.sh" || exit 1         # AGENT_PANE_SCOPES, for wt_closed_pane_scopes
# shellcheck source=../../lib/crate-links.sh
. "${SELF%/*}/../../lib/crate-links.sh" || exit 1         # crate_borrow, for wt_prepare
# shellcheck source=../../lib/agent-store.sh
. "${SELF%/*}/../../lib/agent-store.sh" || exit 1         # store_dir: WT_LOG, the archive and spin-down stores
# shellcheck source=../../../.config/shared-hooks/project-name.sh
. "${PROJECT_NAME_LIB:-${SELF%/*}/../../../.config/shared-hooks/project-name.sh}" || exit 1

WT_ROOT="$(wt_root)" && [ -n "$WT_ROOT" ] || { echo "wt: no worktree root (project-name.sh has no wt_root)" >&2; exit 1; }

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
WT_LOG="${WT_LOG:-$(store_dir wt)/done.log}" || exit 2
# Where `new` takes its per-repo lock. Prefix+F runs in the background now, so nothing
# serializes two presses any more; without the lock both pick the same slot.
WT_LOCK_DIR="${WT_LOCK_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/wt}"
# Where a new pane's command waits for the pane to read it (wt_pane_cmd).
WT_CMD_DIR="$WT_LOCK_DIR/cmd"
# Git prints this beside its own hint to unlock, so it is what the reader of a refusal acts on.
WT_HOLD_REASON='held by wt: wt done or wt reap frees it and refuses a live session; do not unlock it or use -f -f'
# What `agent-core wt` reads: the server wt's calls go to, the slot claims (a claim of this run,
# WT_SELF_PID, is not another `wt new` preparing it) and the prefix that tells wt's own lock.
export WT_SERVER WT_LOCK_DIR WT_HOLD_REASON WT_ROOT WT_PROJECT_MAP WT_SELF_PID=$$

# wt_repo_lock <repo> -- hold the `wt new` lock of <repo> until exit (or until its slot claim), or die.
wt_repo_lock() {
  agent-core wt repo-lock "$1" || panel_die "already preparing a worktree for $1"
  # shellcheck disable=SC2064 # expand <repo> now: the caller's copy is local
  trap "agent-core wt repo-unlock $(printf %q "$1")" EXIT
}
# wt_pane_cmd <cmd> -- set WT_PANE_RUN to the short command a new pane runs for <cmd> and WT_PANE_FILE to the file
# it reads (`agent-core wt pane-cmd`), both empty for an empty <cmd>. Not a $(...): the caller's cleanup needs the file.
wt_pane_cmd() {
  { read -r WT_PANE_RUN; read -r WT_PANE_FILE; } < <(printf %s "$1" | agent-core wt pane-cmd "$WT_CMD_DIR")
  [ -z "$1" ] || [ -n "$WT_PANE_FILE" ]
}

# The functions live in parts by concern in .local/src/tmux/lib/worktree-*.sh; this file keeps the usage text, the globals, the picker and the verb dispatch.
WT_LIB="${SELF%/*}/lib"
# shellcheck source=lib/worktree-fetch.sh
. "$WT_LIB/worktree-fetch.sh" || exit 1     # wt_fetch_pruned, wt_work_reason_fetched; the repo plumbing, tmux state and eligibility are `agent-core wt`
# shellcheck source=lib/worktree-new.sh
. "$WT_LIB/worktree-new.sh" || exit 1       # wt_ensure_session, cmd_new, wt_prepare, cmd_prepare
# shellcheck source=lib/worktree-reap.sh
. "$WT_LIB/worktree-reap.sh" || exit 1      # wt_land, wt_reap, cmd_reap, cmd_revive
# shellcheck source=lib/worktree-archive.sh
. "$WT_LIB/worktree-archive.sh" || exit 1   # cmd_archive, cmd_bundle_state, wt_revive_bundle
# shellcheck source=lib/worktree-done.sh
. "$WT_LIB/worktree-done.sh" || exit 1      # cmd_done, wt_prune_branches, cmd_gc
# shellcheck source=lib/worktree-orphans.sh
. "$WT_LIB/worktree-orphans.sh" || exit 1   # wt_live_panes .. cmd_orphans
# The repo plumbing is agent-core's: one built before its wt group answers every yes-or-no verb with
# a usage error, which the editor, process and submodule checks would read as nothing there, so wt
# refuses to run on it rather than reap a tree in use.
agent-core wt ready 2>/dev/null || panel_die "agent-core on PATH is older than wt and has no wt group; the deploy's build replaces it"

# ── Picker ───────────────────────────────────────────────────────────────────

cmd_pick() {
  panel_need fzf
  panel_fzf_opts
  panel_fzf_table
  panel_fzf_layout

  local me picked
  me="$(printf '%q' "$SELF")"

  picked="$(agent-core wt list | fzf "${PANEL_FZF_OPTS[@]}" "${PANEL_FZF_TABLE[@]}" \
    --with-nth=5 \
    --prompt='worktree > ' \
    --header='enter land · ctrl-n new · ctrl-x reap · ctrl-r reload' \
    --bind="ctrl-n:become($me new)" \
    --bind="ctrl-x:execute($me reap {1} || (printf '\n[any key]'; read -r -n1))+reload($me --list)" \
    --bind="ctrl-r:reload($me --list)" \
    "${PANEL_FZF_LAYOUT[@]}" \
    --preview="$me preview {1}" |
    cut -f1)"

  [ -n "$picked" ] || return 0
  wt_land "$picked"
}

# ── The test seam ────────────────────────────────────────────────────────────
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0

# ── Dispatch ─────────────────────────────────────────────────────────────────
case "${1:-}" in
--list) agent-core wt list ;;
new)
  shift
  cmd_new "$@"
  ;;
_prepare)
  shift
  cmd_prepare "$@"
  ;;
done)
  shift
  cmd_done "$@"
  ;;
reap)
  shift
  wt_reap "$@"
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
  agent-core wt preview "$@"
  ;;
'') cmd_pick ;;
-h | --help) panel_usage ;;
*) panel_die "unknown verb: $1 (try --help)" ;;
esac
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch
