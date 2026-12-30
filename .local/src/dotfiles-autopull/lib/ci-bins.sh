# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# ci-bins.sh - the deploy build CI made of a commit, put where a local build would leave it, so a deploy compiles
# nothing. main-bins.yml builds every tool a deploy installs, at the release profile, while the merge queue tests the
# commit, and uploads them as deploy-bin-<deploy_key>. Why: on 2026-12-30 each merge had the workstation compile what CI
# compiles, 8 CPUs at a time, over dispatch's load line, so no session started. Never tests.yml's fleet-bin: that one is
# built at opt-level 0 for the tests (tests/cargo-ci.env).
# It uses dotfiles-autopull's globals (REPOS, BUILD_DIR, BUILD_TREE), crate-links.sh and origin-repo.sh, so only that script sources it.

CI_BINS_WHY=''  # why the last ci_build failed
CI_BINS_DIR=''  # where the last ci_build left it
CI_BINS_MISS='' # the key this pass found no build of that loads here, so its other crates do not ask again
CI_BINS_OK=''   # the key whose build this pass saw load here

# ci_build <rev> -> 0 with CI_BINS_DIR the kept copy of CI's deploy build of <rev>, fetched when there is none; else 1, and
# CI_BINS_WHY. Kept in $BUILD_DIR/ci/<key>, for the after round and each later <rev> with the same Rust. One that does not
# load here is kept too and each pass looks again, so none downloads it twice and installing what it lacks is enough.
ci_build() {
  local key
  key=$(deploy_key "${REPOS[0]}" "$1") || { CI_BINS_WHY="${1:0:8} lists no Rust inputs"; return 1; }
  CI_BINS_DIR="$BUILD_DIR/ci/$key"
  [ "$key" != "$CI_BINS_MISS" ] || return 1
  [ -d "$CI_BINS_DIR" ] || ci_fetch "$key" "$1" || { CI_BINS_MISS=$key; return 1; }
  [ "$key" = "$CI_BINS_OK" ] || ci_loads || { CI_BINS_MISS=$key; return 1; }
  CI_BINS_OK=$key
}

# ci_loads -> 0 when every binary in CI_BINS_DIR finds its libraries here; else 1, and CI_BINS_WHY names the first miss: a
# library to install (`libssl.so.3 => not found`), or a C library older than the build's (`GLIBC_2.99' not found`).
ci_loads() {
  local miss
  miss=$(grep -om1 -E "[^ \`]+ (=> )?not found" <<<"$(ldd "$CI_BINS_DIR"/* 2>&1)") || return 0
  CI_BINS_WHY="CI's build does not load on this machine: $miss"
  return 1
}

# ci_has <bin>... -> 0 when the build ci_build left holds each <bin>; else 1, and CI_BINS_WHY.
ci_has() {
  local b
  for b in "$@"; do
    [ -f "$CI_BINS_DIR/$b" ] || { CI_BINS_WHY="CI's build has no $b"; return 1; }
  done
}

# ci_fetch <key> <rev> -> 0 with CI's build of <key> in CI_BINS_DIR, and only the newest other build kept beside it. The
# run's commit must be <rev> or behind it: a queue run of a pull request that was thrown out ran that request's own workflow.
ci_fetch() {
  local slug id sha run='' new="$CI_BINS_DIR.new.$$"
  slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] || { CI_BINS_WHY='the checkout has no GitHub origin'; return 1; }
  while read -r id sha; do
    [ -z "$run" ] && git -C "${REPOS[0]}" merge-base --is-ancestor "$sha" "$2" 2>/dev/null && run=$id
  done < <(deploy_runs "$slug" "$1")
  [ -n "$run" ] || { CI_BINS_WHY='CI has no build of it yet'; return 1; }
  mkdir -p "$BUILD_DIR/ci"
  # A stalled download holds the pass lock. measured: 80 s for 157 MB on the workstation, 2026-12-30.
  if ! timeout 300 gh run download "$run" -R "$slug" -n "deploy-bin-$1" -D "$new" >/dev/null 2>&1; then
    rm -rf "$new"
    CI_BINS_WHY="run $run's build did not download"
    return 1
  fi
  chmod +x "$new"/*
  mv "$new" "$CI_BINS_DIR" || { rm -rf "$new"; CI_BINS_WHY="run $run's build could not be kept"; return 1; }
  # shellcheck disable=SC2012 # the names are hashes
  ls -1dt "$BUILD_DIR/ci"/* | tail -n +3 | while IFS= read -r id; do rm -rf "$id"; done
}

# ci_bins <rev> <dir> <bin>... -> 0 with each <bin> of CI's deploy build of <rev> in <dir>; else 1, and CI_BINS_WHY.
ci_bins() {
  local into=$2 b
  ci_build "$1" || return 1
  shift 2
  ci_has "$@" || return 1
  # cargo's stamp says these files are its own build of another key (build_crate): with CI's in their place it is not.
  mkdir -p "$into" && rm -f "$into"/../built-key.* || { CI_BINS_WHY="$into cannot be written"; return 1; }
  for b in "$@"; do
    install -m 755 "$CI_BINS_DIR/$b" "$into/$b" || { CI_BINS_WHY="$b could not be copied"; return 1; }
  done
}

# ci_or_kept staged|after -> true when build_at is done with its crate (its locals rev, rel, crate and bins): CI's build of
# it is in place, or this machine compiles nothing and keeps the binary on disk. False: cargo builds it.
# shellcheck disable=SC2154 # build_at's locals
ci_or_kept() {
  local b new=''
  # shellcheck disable=SC2086 # bins is a list of names
  if ci_bins "$rev" "$BUILD_TREE/target/$rel/release" $bins; then
    for b in $bins; do new+="$crate/target/release/$b"$'\n' CI_TOOK+=" $b "; done
    [ "$1" != after ] || after_installed "$new"
    BUILT+=$new
  elif compiles_here; then
    log "~: cargo builds $bins at ${rev:0:8}: $CI_BINS_WHY"
    return 1
  else
    announce "~: $bins not updated to ${rev:0:8}, the binary on disk stays: $CI_BINS_WHY, and this machine compiles nothing"
  fi
}

# ci_waits <name> <branch> <head> <up> ... -> stays' arguments: succeeds, saying so, when this machine compiles nothing and
# CI's build of <up> is not here or lacks a staged tool, so the checkout stays on its old head: moved without it, that
# front refuses the new bash (exit 3). Only a workspace member's tools: CI never builds a hand-made one. Asked of the build itself, since stage_build builds nothing when local files are in the way. No count of
# passes gets past it; the next landing's or shell's pass asks again.
ci_waits() {
  local bins
  ! compiles_here || return 1
  bins=$(rust_crates "$4" staged | awk -F'\t' '$3 != "" { print $2 }')
  # shellcheck disable=SC2086 # bins is a list of names
  ! { ci_build "$4" && ci_has $bins; } || return 1
  announce "$1: $2 stays at ${3:0:8} until CI's build of ${4:0:8} can be installed ($CI_BINS_WHY)"
}

# compiles_here -> false on a machine whose machine.env says DOTFILES_COMPILE=no: a pass there installs CI's binaries
# or keeps the ones on disk, and never runs cargo. --build, the installer's own request, still compiles.
compiles_here() {
  [ -n "$BUILD_NAMES" ] || [ ! -r "$MACHINE_ENV" ] || [ "$(. "$MACHINE_ENV" >/dev/null 2>&1; printf '%s' "${DOTFILES_COMPILE:-}")" != no ]
}
# Rust or bash: Bash: bootstrap, it installs the Rust tools themselves, on a host with none yet or with a broken one, so it cannot need one | carried by: stays | system: dispatch
