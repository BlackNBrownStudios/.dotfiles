# shellcheck shell=bash
# crate-links.sh: the links a checkout tracks in .local/bin into the Cargo workspace's build
# (.local/bin/agent-queue -> ../src/target/release/agent-queue, the fleet crate's front). Stow
# serves each like any tracked file, and each dangles until its crate is built, so dotfiles-autopull
# and the installer build them, dotfiles-deploy keeps the home link into an unbuilt one, fleet-node
# ready checks them. tests/fail-before.sh borrows them from the base's own build (crate_borrow; `wt new`
# borrows from the main checkout with its Rust twin, deploy::stow::crate_borrow).
# crate_target is the one bash home of the link's shape (shape-grow reads it at a ref, in Python: RUST_FRONT).
# Sourcing it has no side effects; the installer, which runs before the stow, sources it from the checkout.
# crate_target, is_crate_link, crate_link_builds and bin_crate are the bootstrap twin of fleet's deploy/stow.rs, the
# one copy every built tool uses; deploy/tests.rs (the_bootstrap_crate_links_answer_as_stow_rs_does) holds them equal.

# crate_target <link text> -> succeeds when a .local/bin link's text points into a crate's release build, in
# whichever dir under .local its target/ sits. A pull runs the script from before the merge, so it must know a
# layout it has not seen: with the one layout of its day here, #6691's move of every front from
# ../src/fleet/target to ../src/target was built only after the checkout had switched (ar-11431).
crate_target() {
  case $1 in ../../*) return 1 ;; ../*/target/release/*) return 0 ;; esac
  return 1
}

# is_crate_link <checkout> <path> -> succeeds when <path> (relative to <checkout>) is such a link,
# built or not (dotfiles-deploy holds the home link into one that dangles)
is_crate_link() {
  case $2 in .local/bin/*/*) return 1 ;; .local/bin/*) ;; *) return 1 ;; esac
  [ -L "$1/$2" ] || return 1
  crate_target "$(readlink "$1/$2")"
}

# crate_link_builds <checkout> <path> -> succeeds when the checkout holds the crate that builds the binary of
# <path>, a crate link: a workspace member that declares it, or a crate with a target/ of its own
crate_link_builds() {
  local t root
  t=$(readlink "$1/$2") root=${t%/target/release/*}
  if [ "$root" = ../src ]; then bin_crate "$1" "${t##*/}" >/dev/null; else [ -f "$1/.local/${root#../}/Cargo.toml" ]; fi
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
# ready reads too) and is kept, unless it checks no bash (`bash none`) and <from>'s build runs with another line; any
# other, or none, is replaced by a copy of <from>'s. A copy, never a
# link: the front finds its bash entry from its own canonical path, so the copy runs <to>'s bash. Its
# `store` verb is <from>'s port, which is <to>'s while <to> leaves the crate as <from> has it; a
# `cargo build` in <to> replaces the copy. Names each tool it could not give a working build on
# stderr (no build in <from>, a failed copy, or a copy whose --version refuses, as when <from>'s build
# predates <to>'s bash) and returns 1.
crate_borrow() {
  local name t out own theirs rc=0
  while IFS=$'\t' read -r name t; do
    t=${t#"$2/"}
    if own=$("$2/$t" --version 2>/dev/null </dev/null); then
      # Exit 0 proves a fit only for a front that checks a bash; one that checks none (`bash none`) is
      # replaced only by a <from> build that runs with another line (ar-11282).
      case $own in
        *" bash none") theirs=$("$1/$t" --version 2>/dev/null </dev/null) && [ "$theirs" != "$own" ] || continue ;;
        *) continue ;;
      esac
    fi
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
    ! crate_target "$t" || printf '%s\t%s\n' "${path##*/}" "$1/.local/${t#../}"
  done
}

# gone_entries <checkout> <rev> -> the built binary path of each tool whose bash entry (.local/src/<tool>/<tool>)
# <checkout>'s HEAD has and <rev> deletes, when a workspace member at <rev> still builds it. The old binary is a
# front that needs that entry (fleet lib's bash_dir) and exits 78 once a fast-forward deletes it, so
# dotfiles-autopull stages its native build and puts it in before the fast-forward (ar-11572).
gone_entries() {
  local path t
  git -C "$1" diff --name-only --no-renames --diff-filter=D HEAD "$2" -- .local/src 2>/dev/null |
    while IFS= read -r path; do
      t=${path#.local/src/}
      [ "$t" = "${t%%/*}/${t%%/*}" ] || continue
      t=${t%%/*}
      bin_crate "$1" "$t" "$2" >/dev/null || continue
      printf '%s\n' "$1/.local/src/target/release/$t"
    done
}

# bin_crate <checkout> <bin> [rev] -> the workspace member dir (relative to <checkout>) whose Cargo.toml
# declares [[bin]] <bin>, the crate a tool's code lives in now that every member builds
# into the one .local/src/target; read at [rev] when given (a pull builds a head whose members the checkout
# lacks yet); fails when no member does
bin_crate() {
  local d
  for d in $(crate_file "$1" .local/src/Cargo.toml "${3:-}" | sed -n 's/^[[:space:]]*"\([^"]*\)",\{0,1\}$/\1/p'); do
    crate_file "$1" ".local/src/$d/Cargo.toml" "${3:-}" |
      awk -v b="$2" '/^\[/ { s = ($0 == "[[bin]]") } s && $1 == "name" && $3 == "\"" b "\"" { f = 1 } END { exit !f }' || continue
    printf '.local/src/%s\n' "$d"
    return 0
  done
  return 1
}

# member_pkgs <checkout> <rev> -> the [package] names, space separated, of the workspace members in the third field of
# each rust_crates line on stdin, as each member's Cargo.toml at <rev> names it (notes-cli builds the package notes)
member_pkgs() {
  local _c _b m
  while IFS=$'\t' read -r _c _b m; do
    [ -n "$m" ] || continue
    crate_file "$1" "$m/Cargo.toml" "$2" | awk '/^\[/ { p = ($0 == "[package]") } p && $1 == "name" { gsub(/"/, "", $3); print $3; exit }'
  done | tr '\n' ' ' | sed 's/ $//'
}

# crate_file <checkout> <path> [rev] -> <path>'s content, at [rev] when given, else on disk
crate_file() { if [ -n "${3:-}" ]; then git -C "$1" show "$3:$2" 2>/dev/null; else cat "$1/$2" 2>/dev/null; fi; }

# bin_build_dir <checkout> <root> <bin> -> the dir a build of <bin> runs in: its workspace member's, so cargo
# selects that package alone and no other member's features unify into it (fleet's default `front` on hub-core's
# fleet-tools fails hub-core's build, ar-10965); <root> for a crate outside the workspace
bin_build_dir() {
  local m
  if m=$(bin_crate "$1" "$3"); then printf '%s\n' "$1/$m"; else printf '%s\n' "$2"; fi
}

# bin_path <checkout> <source dir, relative> <bin> -> the binary a build of <bin> in <source dir> leaves: every
# crate is a workspace member (timebox joined, ar-12375), so the workspace's one target
bin_path() { printf '%s\n' "$1/.local/src/target/release/$3"; }

# rust_paths <checkout> <rev> -> every tracked path a crate is built from at <rev>, one a line: each crate dir, and the
# outside inputs tests/rust-inputs.txt lists (integ/tree_scans.bats keeps it whole); fails when <rev> has no such list.
# The workspace root is no crate dir: it holds every bash tool and doc too, and that list names its manifest and lock.
rust_paths() {
  local inputs
  inputs=$(git -C "$1" show "$2:tests/rust-inputs.txt" 2>/dev/null) || return 1
  git -C "$1" ls-tree -r --name-only "$2" -- .local/src/ | sed -n 's|^\(\.local/src/.*\)/Cargo\.toml$|\1|p'
  awk '!/^#/ && NF > 1 && $2 !~ /^tests\// { sub(/\/$/, "", $2); print $2 }' <<<"$inputs"
}

# build_paths <checkout> <rev> -> the files that say how <rev>'s deploy build is made, one a line: the paths main-bins.yml
# runs on in a pull request (none before that workflow).
build_paths() {
  git -C "$1" show "$2:.github/workflows/main-bins.yml" 2>/dev/null |
    sed -n '/^  pull_request:/,/^[a-z]/ { s|/\*\*$||; s|^      - ||p; }' || :
}

# deploy_key <checkout> <rev> -> the name of the deploy build of <rev> for this kind of machine (main-bins.yml's
# artifact is deploy-bin-<key>): a hash of the OS and architecture and the git id of every file the build reads, and of
# those that say how it is built, so two commits with the same Rust share one build. Fails with rust_paths.
deploy_key() {
  local p list paths=()
  list=$(rust_paths "$1" "$2" && build_paths "$1" "$2") || return 1
  while IFS= read -r p; do [ -z "$p" ] || paths+=("$p"); done <<<"$list"
  { uname -sm; git -C "$1" ls-tree -r "$2" -- "${paths[@]}"; } | git hash-object --stdin
}

# deploy_runs <owner/repo> <key> -> "<run id> <commit>" of each run holding deploy-bin-<key>, newest first. Only a run of
# the repo's main or its merge queue: any pull request's, a fork's too, can upload an artifact by this name. A queue run
# can still be of a commit that never reached main, so a caller checks the commit. Fails as gh does.
deploy_runs() {
  timeout 60 gh api "repos/$1/actions/artifacts?name=deploy-bin-$2&per_page=30" --jq '.artifacts[]
    | select(.expired | not) | .workflow_run | select(.head_repository_id == .repository_id)
    | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/"))) | "\(.id) \(.head_sha)"'
}
# Rust or bash: Bash: bootstrap, the installer sources it before the stow, and autopull and dotfiles-deploy use it to build and link the crate fronts that do not exist yet | carried by: stays | system: dispatch
