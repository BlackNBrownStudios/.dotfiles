# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into a crate's build
# (.local/bin/agent-queue -> ../src/fleet/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, dotfiles-deploy keeps the home link into an unbuilt one, fleet-node
# ready checks them and tests/fail-before.sh borrows them.
# The one place that knows the link's shape. No side effects on source; the installer, which runs
# before the stow, sources it from the checkout.

# is_crate_link <checkout> <path> -> succeeds when <path> (relative to <checkout>) is such a link,
# built or not (dotfiles-deploy holds the home link into one that dangles)
is_crate_link() {
  case $2 in .local/bin/*/*) return 1 ;; .local/bin/*) ;; *) return 1 ;; esac
  [ -L "$1/$2" ] || return 1
  case $(readlink "$1/$2") in ../src/*/target/release/*) return 0 ;; esac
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

# crate_links_at <checkout> <rev> -> crate_links' lines for the links <rev> tracks, whatever is
# checked out (dotfiles-autopull builds an incoming head's links before it moves the checkout)
crate_links_at() {
  local meta path t
  git -C "$1" ls-tree "$2" -- .local/bin/ 2>/dev/null | while IFS=$'\t' read -r meta path; do
    [ "${meta%% *}" = 120000 ] || continue
    t=$(git -C "$1" cat-file blob "${meta##* }" 2>/dev/null) || continue
    case $t in ../src/*/target/release/*) printf '%s\t%s\n' "${path##*/}" "$1/.local/${t#../}" ;; esac
  done
}
