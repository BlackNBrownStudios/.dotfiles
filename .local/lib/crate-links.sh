# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into a crate's build
# (.local/bin/agent-queue -> ../src/fleet/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, dotfiles-deploy keeps the home link into an unbuilt one, fleet-node
# ready checks them, and `wt new` and tests/fail-before.sh borrow them (crate_borrow).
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

# crate_borrow <from checkout> <to checkout> -> copies <from>'s build of each of <to>'s crate links
# into <to> when <to> has none or an older one, so a fresh worktree's link runs with no build and no
# toolchain. A copy, never a link: the front finds its bash entry from its own canonical path, so the
# copy runs <to>'s bash, and its native verbs refuse with exit 3 when that bash is not the one <from>
# built against. Its `store` verb is <from>'s port, which is <to>'s while <to> leaves the crate as
# <from> has it; a `cargo build` in <to> replaces the copy. Silent; returns 1 when a copy failed.
crate_borrow() {
  local t rc=0
  while IFS=$'\t' read -r _ t; do
    t=${t#"$2/"}
    [ -f "$1/$t" ] && [ "$1/$t" -nt "$2/$t" ] || continue
    # Through a temp name and a rename, so a binary a process still runs is replaced, never written into.
    mkdir -p "$2/${t%/*}" && cp -p "$1/$t" "$2/$t.borrow.$$" && mv -f "$2/$t.borrow.$$" "$2/$t" ||
      { rm -f "$2/$t.borrow.$$"; rc=1; }
  done < <(crate_links "$2")
  return "$rc"
}
