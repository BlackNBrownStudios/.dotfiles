#!/usr/bin/env bash
# sessionizer.sh - pick a repo or a worktree and land in a session named after it.
#
# Usage: sessionizer.sh [dir | verb]
#
#   (no args)     pick with fzf, then switch to (or create) that directory's session;
#                 ctrl-n instead starts a new Claude in a fresh worktree of it (wt new --claude)
#   <dir>         skip the picker and go straight there -- ANY directory, listed or not
#   --list        the candidate rows, one per line. Assertable without a terminal.
#   --name <dir>  the session name that <dir> would produce
#   -h, --help    this text
#
# The list is repos + manifest-declared dirs + worktrees, NOT every directory under the roots:
# a session name is a basename, so a deep walk produced colliding names (`dotfiles` x5) and
# still never reached ~/.worktrees. Any other path is `sessionizer.sh <dir>`.
# A repo nested inside another repo IS a row unless the outer one declares it in .gitmodules --
# see repo_roots, and README.md, "Why a nested repo is a row".
#
# Row sources and the config keys (SESSIONIZER_ROOTS / _PRUNE / _DEPTH, WT_ROOT,
# TMUX_SERVERS_DIR): README.md, "Projects and worktrees (Prefix+f)". Which world a row lands in
# is `tmux-world`'s answer; the rule is in .config/tmux-servers/README.md.

SELF="$(realpath "${BASH_SOURCE[0]}")"
. "${SELF%/*}/panel-lib.sh" || exit 1
# shellcheck source=../../../.config/shared-hooks/project-name.sh
. "${PROJECT_NAME_LIB:-${SELF%/*}/../../../.config/shared-hooks/project-name.sh}" || exit 1   # wt_root

# Colon-separated, not space-separated, because these are PATHS and a directory may contain a
# space -- which the space-delimited form simply cannot express. That is not hypothetical: it
# is the documented limitation of .config/tmux-servers/*.conf (README: "the manifest is
# whitespace-delimited, so a session directory containing a space cannot be expressed there"),
# and the first draft of this file reintroduced it. The test sandbox's path contains a space by
# design, which is what caught it.
# shellcheck source=../../lib/dotfiles-repos.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../lib/dotfiles-repos.sh"
IFS=: read -r -a ROOTS <<< "${SESSIONIZER_ROOTS:-$HOME/dev:$HOME/bin:$HOME/src:$PUB:$PRIV:$HOME/.notes}"
# `vendor` and `.claude` are here for the same reason `node_modules` is: they hold real git
# checkouts that are somebody else's code or an agent's scratch, and nesting is now allowed
# (see repo_roots), so the walk has to be told about them rather than being saved by accident.
IFS=: read -r -a PRUNE <<< "${SESSIONIZER_PRUNE:-.git:.github:.claude:node_modules:vendor:.venv:venv:__pycache__:build:dist:target:out:.next:.cache:.npm:.cargo:.pytest_cache:.idea:.vscode:.vs:.DS_Store:.tmp:.temp}"
# How deep to look FOR A REPO under a root, not how deep a row may be.
SESSIONIZER_DEPTH="${SESSIONIZER_DEPTH:-4}"
# session_name <dir> -- the session this directory lands in. panel-lib owns the rule
# (leading dot stripped, interior dots folded); this is the `--name` verb's front door.
session_name() { panel_session_name "$1"; }

# declared_dirs -- the manifests' own directories, when they exist on this machine.
#
# Not redundant with repo_roots: a declared directory can sit INSIDE a repo (~/.notes/lab is a
# subdirectory of the ~/.notes repo, and had its own keybind before this picker existed), or be
# a repo this machine has never cloned. The manifest is the routing table, so whatever it names
# is by definition somewhere this setup expects to work.
declared_dirs() {
  local world name dir
  while read -r world name dir; do
    [ -d "$dir" ] && printf '%s\n' "$dir"
  done <<< "$(tmux-world rows)"
  return 0
}

# current_world -- the socket this client is on (`hub`), or nothing outside tmux.
#
# The socket basename, from $TMUX. `default` is
# the unnamed server and is nobody's world, so it is reported as such: a directory declared
# in hub.conf, picked from the default socket, should still go to hub.
current_world() {
  local sock
  panel_in_tmux || return 1
  sock="$(tmux display-message -p '#{socket_path}' 2>/dev/null)" || return 1
  sock="${sock##*/}"
  [ -n "$sock" ] && [ "$sock" != default ] && printf '%s\n' "$sock"
}

# declared_submodule <repo> <relpath> -- true if <repo>/.gitmodules declares <relpath> as a
# dependency: declared, and its section does not carry `tmux-picker = true`.
#
# The opt-in is for a submodule that is a project of its own and only LIVES inside the repo
# (.dotfiles/.local/src/android-suite). It is a key in .gitmodules because that file is where
# ownership is already recorded; a tmux-servers manifest line would list it too, but `ensure`
# recreates every manifest session on each hop into the world, so it could never be closed.
#
# The parse is textual and never shells out to git, because this runs once per nested repo
# inside a popup and because the test fixtures are `mkdir .git` trees, not real repos -- a
# rule only assertable against a live clone is a rule the suite cannot hold.
#
# `path` has to be anchored: a bare `path*` glob also matches `pathspec`, and .gitmodules is
# ordinary git-config, so the key may be indented and spaced however the writer felt. A key
# belongs to the section above it, so the verdict is taken at each section's end.
declared_submodule() {
  local gm="$1/.gitmodules" line match=0 optin=0
  [ -r "$gm" ] || return 1
  while IFS= read -r line || [ -n "$line" ]; do
    if [[ "$line" =~ ^[[:space:]]*\[ ]]; then
      [ "$match" = 1 ] && [ "$optin" = 0 ] && return 0
      match=0 optin=0
    elif [[ "$line" =~ ^[[:space:]]*path[[:space:]]*=[[:space:]]*(.*[^[:space:]])[[:space:]]*$ ]]; then
      [ "${BASH_REMATCH[1]}" = "$2" ] && match=1
    elif [[ "$line" =~ ^[[:space:]]*tmux-picker[[:space:]]*=[[:space:]]*true[[:space:]]*$ ]]; then
      optin=1
    fi
  done < "$gm"
  [ "$match" = 1 ] && [ "$optin" = 0 ]
}

# repo_roots <root>... -- every git repo under these roots, nested ones included.
#
# Nesting is not depth, it is ownership: a repo the one above it DECLARES in .gitmodules is a
# pinned dependency parked at a commit somebody else chose, and drops out; an UNdeclared nested
# repo is a checkout someone put there to work in, on its own branch, and is a row. Dropping
# every nested repo instead hides `engine`'s three unity-core checkouts (gitlinks, no
# .gitmodules, three live feature branches) behind `engine` on every machine. Vendored trees
# need no rule here: `vendor` and `node_modules` stop the walk before it sees them.
#
# The input must be SORTED AFTER the /.git suffix is stripped, not before: a proper prefix
# sorts ahead of the longer string, so stripped paths put every parent before its children
# (`/a/.config/x/.git` sorts before `/a/.git`, which is the wrong order). Both loops below
# depend on that -- an enclosing repo has to be seen before the repo inside it.
repo_roots() {
  local prune_expr=() p dir k seen=() keep=() parent
  for p in "${PRUNE[@]}"; do prune_expr+=(-name "$p" -o); done
  unset "prune_expr[${#prune_expr[@]}-1]"

  # The `.git` clause comes FIRST and prunes itself: find takes the leftmost match, so a
  # `.git` in the prune list (it is there, and has to stay there for the descent) can no
  # longer swallow the very thing being searched for. Depth is +1 because a repo allowed to
  # sit DEPTH below a root keeps its .git one level deeper still.
  while IFS= read -r dir; do
    # The NEAREST enclosing repo, which is the last prefix to match: every prefix of $dir
    # sorts before it, and among prefixes the longest sorts last. `seen` and not `keep` --
    # a dropped submodule is still the parent of anything under it.
    parent=
    for k in "${seen[@]}"; do
      case "$dir" in "$k"/*) parent="$k" ;; esac
    done
    seen+=("$dir")
    [ -n "$parent" ] && declared_submodule "$parent" "${dir#"$parent"/}" && continue
    keep+=("$dir")
  done < <(find "$@" -maxdepth "$((SESSIONIZER_DEPTH + 1))" \
    -name .git -print -prune -o \
    \( "${prune_expr[@]}" \) -prune 2>/dev/null | sed 's|/\.git$||' | LC_ALL=C sort -u)

  [ "${#keep[@]}" -eq 0 ] || printf '%s\n' "${keep[@]}"
  return 0
}

# worktree_dirs -- the worktrees parked under $WT_ROOT.
#
# Reads the filesystem rather than shelling out to `wt --list`: a picker must not need another
# panel on PATH, and that verb runs git per row to report branch and state, none of which a
# path list uses. Only $WT_ROOT, deliberately -- worktrees belong in one place, and a stray
# checkout elsewhere is not something to advertise as a session.
#
# A linked worktree's `.git` is a FILE (a gitdir: pointer) where a main checkout's is a
# directory, so that one test both finds worktrees and rejects whatever else was parked here.
# is_linked_checkout (lib/origin-repo.sh) is the fuller version of the same rule.
worktree_dirs() {
  local d
  for d in "$(wt_root)"/*/; do
    d="${d%/}"
    [ -f "$d/.git" ] && printf '%s\n' "$d"
  done
  return 0
}

cmd_list() {
  local roots=() r
  for r in "${ROOTS[@]}"; do [ -d "$r" ] && roots+=("$r"); done
  # No existing root is not "no results" -- it means the config is wrong, and a picker that
  # opens empty looks identical to one whose search legitimately found nothing.
  [ "${#roots[@]}" -gt 0 ] || panel_fail "none of the configured roots exist: ${ROOTS[*]}" || return 1

  # A declared directory is usually a repo too, and a worktree of a repo under a root is not,
  # so the sources overlap in one direction only. Dedupe keeps first-seen order.
  {
    repo_roots "${roots[@]}"
    declared_dirs
    worktree_dirs
  } | awk '!seen[$0]++'
}

# --tiebreak=index, because --list already puts repos ahead of worktrees and fzf's default
# `length` tiebreak undid it: a ~/.worktrees path is shorter than most repo paths, so typing
# `unity-core-playground` ranked 27 of its worktrees above the checkout itself. A row only
# loses its list position on a tie; a query that names the worktree still scores it higher.
PICK_FLAGS=(--tiebreak=index --prompt='directory > ')

# Prints the key (empty for Enter, or ctrl-n) on line 1 and the row on line 2: --expect, kept
# out of PICK_FLAGS because the ranking tests reuse those with --filter.
cmd_pick() {
  panel_need fzf
  panel_fzf_opts
  cmd_list | fzf "${PANEL_FZF_OPTS[@]}" "${PICK_FLAGS[@]}" --expect=ctrl-n \
    --header='enter go  ctrl-n new Claude in a fresh worktree'
}

# go <dir> -- ensure the session exists, then land in it.
#
# Replaces a `pgrep tmux` probe plus a bare `switch-client`. That pair had a real hole: run
# from a plain shell while a server happened to be up, it created the session detached and then
# called switch-client with no client attached, which fails. panel_focus_session branches on
# $TMUX, which is the actual question, so the pgrep goes away.
go() {
  local dir="$1" world name
  [ -d "$dir" ] || panel_die "not a directory: $dir"
  read -r world name <<< "$(tmux-world route "$dir")"

  # It lives somewhere else: hand the hop to tmx, which owns crossing worlds
  # (detach-client -E and `ensure` on the far side). `goto` and not `land`
  # -- land is the far side and would skip the detach; see `enter` in fleet/src/tmx/land.rs.
  #
  # This is reached from inside a display-popup, which is fine and is not new: Prefix+P
  # (`tmx pick`) is a popup that hops worlds exactly this way.
  if [ "$world" != here ] && [ "$world" != "$(current_world)" ]; then
    panel_need tmx
    # A worktree or an undeclared repo is in no manifest, so tmx's ensure cannot wake it and
    # land would fall back to that world's last session. Make it on its own server first.
    declared_dirs | grep -qxF -- "${dir%/}" ||
      tmux -L "$world" has-session -t "=$name" 2>/dev/null ||
      tmux -L "$world" new-session -ds "$name" -c "$dir"
    exec tmx goto "$world" "$name"
  fi

  panel_ensure_session "$name" "$dir"
  panel_focus_session "$name"
}

[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0

case "${1:-}" in
--list) cmd_list ;;
--name)
  [ $# -eq 2 ] || panel_die "--name needs a directory"
  session_name "$2"
  ;;
-h | --help) panel_usage ;;
'')
  # A hop client's key opens the picker on the machine it came from.
  if [ -n "${TMUX:-}" ] && tmx redirect popup @src/tmux/sessionizer.sh; then exit 0; fi
  picked="$(cmd_pick)" || exit 1
  selected="${picked#*$'\n'}"
  [ -n "$selected" ] && [ "$selected" != "$picked" ] || exit 0 # cancelled; not an error
  if [ "${picked%%$'\n'*}" = ctrl-n ]; then
    panel_need wt
    exec wt new --claude -c "$selected" >/dev/null
  fi
  go "$selected"
  ;;
-*) panel_die "unknown verb: $1 (try --help)" ;;
*) go "$1" ;;
esac
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
