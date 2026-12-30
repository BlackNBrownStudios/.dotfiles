# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# ci-bins.sh - the binaries CI built for a commit, put where a local build would leave them, so a deploy compiles
# nothing. tests.yml's queue-bin uploads the fleet fronts as the `fleet-bin` artifact of the run that tested the commit
# main moved to, with fleet-bin.ids naming the git id of each input. Why: on 2026-12-30 each merge had the workstation
# compile the fleet crate CI had just built, 8 CPUs at a time, over dispatch's load line, so no session started.
# It uses dotfiles-autopull's globals (REPOS, BUILD_TREE) and origin-repo.sh, so only that script sources it.

# ci_bins <rev> <dir> <bin>... -> 0 with each <bin> CI built from <rev>'s inputs in <dir>; else 1 and CI_BINS_WHY says
# why. One artifact is kept in $BUILD_TREE/ci (a pass and its after round each have their own), and used again for each <rev> with the same inputs.
CI_BINS_WHY=''
ci_bins() {
  local rev=$1 into=$2 got="$BUILD_TREE/ci" slug id b fronts
  shift 2
  # Asked before any download: a crate CI publishes no binary of would fetch the others for nothing.
  fronts=$(git -C "${REPOS[0]}" show "$rev:.local/src/fleet/Cargo.toml" 2>/dev/null)
  for b in "$@"; do
    grep -qxF "name = \"$b\"" <<<"$fronts" || { CI_BINS_WHY="CI publishes no $b"; return 1; }
  done
  if ! ci_bins_match "$rev" "$got"; then
    slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] || { CI_BINS_WHY='the checkout has no GitHub origin'; return 1; }
    id=$(timeout 60 gh api "repos/$slug/actions/workflows/tests.yml/runs?head_sha=$rev&per_page=10" --jq '.workflow_runs[].id' 2>/dev/null |
      while IFS= read -r id; do
        [ -z "$(timeout 60 gh api "repos/$slug/actions/runs/$id/artifacts?name=fleet-bin" --jq '.artifacts[] | select(.expired | not) | .id' 2>/dev/null </dev/null)" ] || { echo "$id"; break; }
      done)
    [ -n "$id" ] || { CI_BINS_WHY="no CI run of ${rev:0:8} has its binaries"; return 1; }
    rm -rf "$got.new"
    # A stalled download holds the pass lock; measured: 157 MB in the workstation's 2026-12-30 runs.
    timeout 300 gh run download "$id" -R "$slug" -n fleet-bin -D "$got.new" >/dev/null 2>&1 || {
      rm -rf "$got.new"
      CI_BINS_WHY="run $id's binaries did not download"
      return 1
    }
    ci_bins_match "$rev" "$got.new" || { rm -rf "$got.new"; CI_BINS_WHY="run $id built other inputs than ${rev:0:8} has"; return 1; }
    rm -rf "$got" && mv "$got.new" "$got" || { CI_BINS_WHY="run $id's binaries could not be kept"; return 1; }
  fi
  for b in "$@"; do
    [ -f "$got/$b" ] || { CI_BINS_WHY="CI's build of ${rev:0:8} lacks $b"; return 1; }
  done
  mkdir -p "$into" || { CI_BINS_WHY="$into cannot be made"; return 1; }
  for b in "$@"; do
    install -m 755 "$got/$b" "$into/$b" || { CI_BINS_WHY="$b could not be copied"; return 1; }
  done
}

# ci_bins_match <rev> <dir> -> true when <dir>'s fleet-bin.ids names this machine's architecture and the git id <rev>
# has for every input. The same test agent-land's overlay gate makes (same_inputs, land/gate/overlay.rs).
ci_bins_match() {
  local ids="$2/fleet-bin.ids" want here
  [ -s "$ids" ] && [ "$(head -n 1 "$ids")" = "$(uname -m)" ] || return 1
  want=$(sed 1d "$ids") && [ -n "$want" ] || return 1
  here=$(sed "s|^\(.*\) [^ ]*\$|$1:\1|" <<<"$want" | git -C "${REPOS[0]}" cat-file --batch-check='%(objectname)' 2>/dev/null | sed 's/^.* missing$/missing/')
  [ "$here" = "$(sed 's/^.* //' <<<"$want")" ]
}

# ci_or_kept staged|after -> true when build_at is done with its crate (its locals rev, rel, crate and bins): CI's build of
# the same inputs is in place, or this machine compiles nothing and keeps the binary on disk. False: cargo builds it.
# shellcheck disable=SC2154 # build_at's locals
ci_or_kept() {
  local b new=''
  # shellcheck disable=SC2086 # bins is a list of names
  if ci_bins "$rev" "$BUILD_TREE/target/$rel/release" $bins; then
    for b in $bins; do new+="$crate/target/release/$b"$'\n' CI_TOOK+=" $b "; done
    [ "$1" != after ] || after_installed "$new"
    BUILT+=$new
  elif compiles_here; then
    return 1
  else
    announce "~: $bins not updated to ${rev:0:8}, the binary on disk stays: $CI_BINS_WHY, and this machine compiles nothing"
  fi
}

# compiles_here -> false on a machine whose machine.env says DOTFILES_COMPILE=no: a pass there installs CI's binaries
# or keeps the ones on disk, and never runs cargo. --build, the installer's own request, still compiles.
compiles_here() {
  [ -n "$BUILD_NAMES" ] || [ ! -r "$MACHINE_ENV" ] || [ "$(. "$MACHINE_ENV" >/dev/null 2>&1; printf '%s' "${DOTFILES_COMPILE:-}")" != no ]
}
# Rust or bash: Bash: glue, runs gh and git and copies files, with no store logic | carried by: stays | system: dispatch
