# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into a crate's build
# (.local/bin/agent-queue -> ../src/fleet/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, dotfiles-deploy keeps the home link into an unbuilt one, fleet-node
# ready checks them and tests/fail-before.sh fills them in the base's worktree from the base's build.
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
