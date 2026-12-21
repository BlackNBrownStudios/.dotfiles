# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into the Cargo workspace's build
# (.local/bin/agent-queue -> ../src/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, dotfiles-deploy keeps the home link into an unbuilt one, fleet-node
# ready checks them. `wt new` (from the main checkout) and tests/fail-before.sh (from the base's own
# build) borrow them (crate_borrow); tests/pick.sh picks the tests that run one when a change rebuilds
# its crate (fronts).
# The one place that knows the link's shape. Sourcing it has no side effects; the installer, which runs
# before the stow, sources it from the checkout.

# is_crate_link <checkout> <path> -> succeeds when <path> (relative to <checkout>) is such a link,
# built or not (dotfiles-deploy holds the home link into one that dangles)
is_crate_link() {
  case $2 in .local/bin/*/*) return 1 ;; .local/bin/*) ;; *) return 1 ;; esac
  [ -L "$1/$2" ] || return 1
  case $(readlink "$1/$2") in ../src/target/release/*) return 0 ;; esac
  return 1
}

# crate_links <checkout> -> "<name><TAB><built binary path under <checkout>>" per such link
crate_links() {
  local link t
  for link in "$1"/.local/bin/*; do
    is_crate_link "$1" ".local/bin/${link##*/}" || continue
    t=$(readlink "$link")
    printf '%s\t%s\n' "${link##*/}" "$1/.local/${t#../}"
  done
}

# crate_borrow <from checkout> <to checkout> -> gives <to> a working build of each of its crate links.
# A build whose `--version` exits 0 fits its checkout's bash (the front's contract, which fleet-node
# ready reads too) and is kept; any other, or none, is replaced by a copy of <from>'s. A copy, never a
# link: the front finds its bash entry from its own canonical path, so the copy runs <to>'s bash. Its
# `store` verb is <from>'s port, which is <to>'s while <to> leaves the crate as <from> has it; a
# `cargo build` in <to> replaces the copy. Names each tool it could not give a working build on
# stderr (no build in <from>, a failed copy, or a copy whose --version refuses, as when <from>'s build
# predates <to>'s bash) and returns 1.
crate_borrow() {
  local name t out rc=0
  while IFS=$'\t' read -r name t; do
    t=${t#"$2/"}
    "$2/$t" --version >/dev/null 2>&1 </dev/null && continue
    if [ ! -f "$1/$t" ]; then
      echo "crate_borrow: $name: $1 has no build to copy" >&2
      rc=1
      continue
    fi
    # Through a temp name and a rename, so a binary a process still runs is replaced, never written into.
    if ! { mkdir -p "$2/${t%/*}" && cp -p "$1/$t" "$2/$t.borrow.$$" && mv -f "$2/$t.borrow.$$" "$2/$t"; }; then
      rm -f "$2/$t.borrow.$$"
      echo "crate_borrow: $name: could not copy $1/$t" >&2
      rc=1
      continue
    fi
    out=$("$2/$t" --version 2>&1 </dev/null) ||
      { echo "crate_borrow: $name: the copy's --version refused: ${out//$'\n'/; }" >&2; rc=1; }
  done < <(crate_links "$2")
  return "$rc"
}

# crate_links_at <checkout> <rev> -> crate_links' lines for the links <rev> tracks, whatever is
# checked out (dotfiles-autopull builds an incoming head's links before it moves the checkout)
crate_links_at() {
  local meta path t
  git -C "$1" ls-tree "$2" -- .local/bin/ 2>/dev/null | while IFS=$'\t' read -r meta path; do
    [ "${meta%% *}" = 120000 ] || continue
    t=$(git -C "$1" cat-file blob "${meta##* }" 2>/dev/null) || continue
    case $t in ../src/target/release/*) printf '%s\t%s\n' "${path##*/}" "$1/.local/${t#../}" ;; esac
  done
}

# bin_crate <checkout> <bin> -> the workspace member dir (relative to <checkout>) whose Cargo.toml
# declares [[bin]] <bin>, the crate a tool's code and deploy-check live in now that every member builds
# into the one .local/src/target; fails when no member does
bin_crate() {
  local m d
  for m in "$1"/.local/src/*/Cargo.toml; do
    d=${m%/Cargo.toml}
    ws_member "$1" "${d##*/}" || continue
    awk -v b="$2" '/^\[/ { s = ($0 == "[[bin]]") } s && $1 == "name" && $3 == "\"" b "\"" { f = 1; exit } END { exit !f }' "$m" 2>/dev/null || continue
    m=${m#"$1/"}
    printf '%s\n' "${m%/Cargo.toml}"
    return 0
  done
  return 1
}

# ws_member <checkout> <dir name> -> succeeds when .local/src/<dir name> is a member the workspace's
# Cargo.toml lists; a crate checked out beside them (a submodule, a hand-built one) builds on its own
ws_member() { grep -qE "^[[:space:]]*\"$2\",?\$" "$1/.local/src/Cargo.toml" 2>/dev/null; }
