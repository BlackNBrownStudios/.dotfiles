# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into a crate's build
# (.local/bin/agent-queue -> ../src/fleet/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, fleet-node ready checks them and tests/fail-before.sh borrows them.
# The one place that knows the link's shape. No side effects on source; the installer, which runs
# before the stow, sources it from the checkout.

# crate_links <checkout> -> "<name><TAB><built binary path under <checkout>>" per such link
crate_links() {
  local link t
  for link in "$1"/.local/bin/*; do
    [ -L "$link" ] || continue
    t=$(readlink "$link")
    case $t in ../src/*/target/release/*) printf '%s\t%s\n' "${link##*/}" "$1/.local/${t#../}" ;; esac
  done
}
