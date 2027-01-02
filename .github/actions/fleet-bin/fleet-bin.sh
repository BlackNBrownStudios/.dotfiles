#!/usr/bin/env bash
# fleet-bin.sh - the fleet fronts tests.yml's queue-bin builds, kept in the LAN registry for jobs
# that cannot build them (ar-9054): the private repo's gate-guard and ledger jobs run on light pods
# with no rust image and a 5 minute budget.
#
#   fleet-bin.sh inputs [rev]        what rev's fronts build from (default HEAD), one path a line (files and folders)
#   fleet-bin.sh fronts              the front binaries, one path a line
#   fleet-bin.sh key [rev]           the cache key of rev's fronts (default HEAD), from git object ids
#   fleet-bin.sh ids [rev]           what that key hashes (the machine, then "<input> <git id>" a line), with
#                                    this script's own id second: queue-bin's fleet-bin.ids
#   fleet-bin.sh base-key <rev>      the key rev's own fleet-bin.sh gives rev, the one queue-bin-save saved
#                                    rev's fronts under even when this checkout edits the inputs
#   fleet-bin.sh fetch <checkout> <front>...
#                                    env REGISTRY, PASSWORD: restore the named fronts of the checkout's HEAD,
#                                    and no other, from the registry and check each one's --version
#                                    (FLEET_BIN_WHOLE=true restores every front and checks the named ones); a
#                                    main checkout whose HEAD has none yet moves to the newest commit that has them
#
# The key hashes the git ids of the inputs, not their bytes, so a blob:none sparse checkout (the
# private jobs' view of this repo) computes the same key as queue-bin-save's text-only one. That job saves
# under it on the schedule and a manual run, and main-fronts.yml on each merge, minutes after the commit is
# on main. A fetch takes an exact key: a nearby build is of other sources than the checkout's. So a checkout of main whose HEAD has no fronts yet is moved back to the
# newest first-parent commit that has them (FRONTS_BACK), the tools as they stood a few merges earlier,
# as if the job had started then. A merge base, which must stay put, a checkout off main, and a main one no
# walk served wait for the key (FRONTS_TRIES).
# Env FLEET_BIN_SET=notes does all of this for the notes CLI instead, the debug build the bats cases run (queue-bin's
# test-bin): its own key, as notes-cli builds from more than the fronts do. Unset is the fronts.
# Callers: tests.yml (queue-bin's paths, queue-bin-save's key and save, the image job's fail-before-base and base-key) and action.yml beside this.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
case "${FLEET_BIN_SET:-fronts}" in
  fronts) NAME=fleet-bin CRATE=.local/src/fleet REL=.local/src/target/release ;;
  notes) NAME=notes-bin CRATE=.local/src/notes-cli REL=.local/src/target/debug ;;
  *) echo "fleet-bin: no set named $FLEET_BIN_SET (fronts, notes)" >&2; exit 2 ;;
esac
# A fetch of main's newest commit can come before main-fronts.yml has saved it: that run took p50 85 s, p99 263 s
# from created to done (93 green runs to 2026-12-31), one that finds no queue run first builds them in a run of
# its own, one that fails saves nothing, and the callers have 5 minutes. So a main checkout does not wait: it walks
# back at most FRONTS_BACK first-parent commits to the newest key the registry holds. measured: main took 534 merges in the 48 h to
# 2026-12-31 (about 11 an hour), so 20 is over an hour of merges; the registry keeps the 50 newest tags
# whatever their age (home-config apps/ci-registry), so a quiet day leaves these in place.
FRONTS_BACK=20
# A checkout that cannot move (fail-before's merge base, a commit off main) or found nothing to move to asks again for
# its key. The registry sends no event when a tag lands and this job may be on another forge: one loop, one cadence,
# bounded inside the job's 5 minutes.
FRONTS_EVERY_S=10
FRONTS_TRIES=16

# inputs [rev]: what the set builds from at rev (default HEAD), one path a line, sorted: the build settings, its
# crate and each crate it takes by path at any depth, and each path tests/rust-inputs.txt lists for those crates. That file
# is the one list of a crate's outside inputs (integ/tree_scans.bats holds it to the sources), so nothing is listed here
# by hand. It is an input itself: a row it gains moves the key, and agent-land's overlay gate (fleet-bin.ids) sees the
# list change. Read from git at rev, like front_paths: the jobs that call this have no cargo.
inputs() {
  local rev=${1:-HEAD} todo=("$CRATE") crates=() c d toml list
  list=$(git show "$rev:tests/rust-inputs.txt") || { echo "fleet-bin: tests/rust-inputs.txt is not in $rev" >&2; return 1; }
  while [ ${#todo[@]} -gt 0 ]; do
    c=${todo[0]}
    todo=("${todo[@]:1}")
    [[ " ${crates[*]} " != *" $c "* ]] || continue
    toml=$(git show "$rev:$c/Cargo.toml") || { echo "fleet-bin: $c/Cargo.toml is not in $rev" >&2; return 1; }
    crates+=("$c")
    # A dependency by path: name = { path = "..", ... }. A [[bin]]'s path = "src/..." starts its line, so it is not one.
    while read -r d; do
      [ -z "$d" ] || todo+=("$(realpath -m --relative-to=/r "/r/$c/$d")")
    done < <(sed -n 's/#.*//; s/^[A-Za-z0-9_-]* *= *{.*[{ ,]path *= *"\([^"]*\)".*/\1/p' <<<"$toml")
  done
  {
    printf '%s\n' tests/Dockerfile tests/cargo-ci.env tests/rust-toolchain tests/rust-inputs.txt .local/src/Cargo.toml .local/src/Cargo.lock "${crates[@]}"
    for c in "${crates[@]}"; do
      awk -v c="$c" '$1 == c { sub(/\/$/, "", $2); print $2 }' <<<"$list"
    done
  } | LC_ALL=C sort -u
}

# front_paths: a front is a [[bin]] of the fleet crate, so its Cargo.toml is the one list. Read as text from git at
# HEAD, like fronts_ids: the jobs that call this have no cargo, and main-fronts' sparse checkout holds only
# .github/actions, so the file is not on disk there (a blob:none clone fetches the one blob).
front_paths() {
  local names toml
  [ "$NAME" = fleet-bin ] || { echo "$REL/notes"; return; }
  toml=$(git -C "$here" show HEAD:.local/src/fleet/Cargo.toml) || { echo "fleet-bin: the fleet crate's Cargo.toml is not in HEAD" >&2; return 1; }
  names=$(sed -n '/^\[\[bin\]\]$/,/^name = /s/^name = "\(.*\)"$/\1/p' <<<"$toml" | LC_ALL=C sort)
  [ -n "$names" ] || { echo "fleet-bin: no [[bin]] name read from the fleet crate's Cargo.toml" >&2; return 1; }
  sed "s#^#$REL/#" <<<"$names"
}

# fronts_ids <rev> [list]: what the key hashes, the machine then "<input> <git id>" a line; an input missing at rev reads
# as missing, so adding it later moves the key. With list, the second line is this script's own id at rev, which names
# the inputs: agent-land's overlay gate checks an artifact's lines against its rev, and an input a newer list adds must
# not go unchecked (ar-11875).
fronts_ids() {
  local rev=$1 p id list self=.github/actions/fleet-bin/fleet-bin.sh
  git rev-parse -q --verify "$rev^{commit}" >/dev/null || { echo "fleet-bin: $rev is not a commit here" >&2; return 1; }
  list=$(inputs "$rev") || return 1
  uname -m
  [ -z "${2-}" ] || echo "$self $(git rev-parse -q --verify "$rev:$self" || echo missing)"
  while read -r p; do
    id=$(git rev-parse -q --verify "$rev:$p") || id=missing
    echo "$p $id"
  done <<<"$list"
}

fronts_key() {
  local ids
  ids=$(fronts_ids "$1") || return 1
  echo "$NAME-$(printf '%s\n' "$ids" | sha256sum | cut -c1-32)"
}

# base_key <rev>: rev's own script over rev's own inputs, as queue-bin-save keyed rev when it ran.
base_key() {
  local rev=$1 own rc=0
  own=$(mktemp "${RUNNER_TEMP:-/tmp}/fleet-bin-base.XXXXXX")
  git show "$rev:.github/actions/fleet-bin/fleet-bin.sh" >"$own" || { rm -f "$own"; echo "fleet-bin: $rev has no fleet-bin.sh" >&2; return 1; }
  bash "$own" key "$rev" || rc=$?
  rm -f "$own"
  return "$rc"
}

# restore <dir> <key> <out>: 0 the key's copies of the WANT paths are unpacked in dir, 1 the registry holds no such key, 2 the registry
# failed (cache-miss=<why> in out).
restore() {
  : >"$3"
  local rc=0
  CACHE_NAME=$NAME CACHE_PATHS=$WANT CACHE_DIR=$1 KEY=$2 RESTORE_KEYS='' GITHUB_OUTPUT=$3 "$here/../cargo-cache/cargo-cache.sh" restore || rc=$?
  [ "$rc" -eq 0 ] || { echo "cache-miss=cargo-cache.sh restore exited $rc" >>"$3"; return 2; }
  ! grep -qx cache-hit=true "$3" || return 0
  ! grep -q '^cache-miss=' "$3" || return 2
  return 1
}

# walk_back <dir> <out>: when HEAD is a commit of origin's main, restore the fronts of the newest of its FRONTS_BACK
# first-parent commits the registry holds and check that commit out in dir, returning as restore does. Any other
# checkout (a PR's own commit) stays put and returns 1. Each commit is keyed by its own script (base_key), as
# main-fronts.yml keyed it when it saved.
walk_back() {
  local dir=$1 out=$2 tip deepen=() revs rev k n=0 rc
  tip=$(git -C "$dir" rev-parse --short HEAD)
  # actions/checkout clones one commit deep; the parents come as commits and trees alone (blob:none).
  [ "$(git -C "$dir" rev-parse --is-shallow-repository)" != true ] || deepen=(--deepen="$FRONTS_BACK")
  git -C "$dir" fetch -q --no-tags --filter=blob:none "${deepen[@]}" origin main || {
    echo "::warning::fleet-bin: fetching main's history before $tip failed, so no older commit's fronts were looked for"
    return 1
  }
  git -C "$dir" merge-base --is-ancestor HEAD FETCH_HEAD 2>/dev/null || return 1
  revs=$(git -C "$dir" rev-list --first-parent --max-count="$FRONTS_BACK" HEAD^ 2>/dev/null) || revs=
  for rev in $revs; do
    n=$((n + 1))
    k=$(cd "$dir" && base_key "$rev") || { echo "::warning::fleet-bin: no key for $rev, so its fronts were not looked for"; continue; }
    rc=0
    restore "$dir" "$k" "$out" || rc=$?
    [ "$rc" -ne 1 ] || continue
    [ "$rc" -eq 0 ] || return "$rc"
    git -C "$dir" checkout -q --detach "$rev" || { rm -f "$out"; echo "::error::fleet-bin: checking out $rev in $dir failed"; exit 1; }
    echo "::warning::fleet-bin: the registry holds no fronts for main's $tip yet (main-fronts.yml saves them minutes after a merge), so this job runs $(git -C "$dir" rev-parse --short HEAD), $n first-parent commit(s) back, with its fronts"
    return 0
  done
  return 1
}

fetch_fronts() {
  local dir=$1 k out f why try rc=0 short miss
  shift
  [ $# -gt 0 ] || { echo "usage: fleet-bin.sh fetch <checkout> <front>..." >&2; exit 2; }
  : "${REGISTRY:?}" "${PASSWORD:?}"
  if [ "${FLEET_BIN_WHOLE:-}" = true ]; then WANT=$(front_paths); else WANT=$(printf "$REL/%s\n" "$@"); fi
  k=$(cd "$dir" && fronts_key HEAD)
  short=$(git -C "$dir" rev-parse --short HEAD)
  out=$(mktemp "${RUNNER_TEMP:-/tmp}/fleet-bin.XXXXXX")
  restore "$dir" "$k" "$out" || rc=$?
  if [ "$rc" -eq 1 ] && [ "${FLEET_BIN_MERGE_BASE:-}" != true ]; then
    rc=0
    walk_back "$dir" "$out" || rc=$?
  fi
  # A merge base, or a checkout no walk served: only a key not there yet is worth another look.
  for ((try = 2; rc == 1 && try <= FRONTS_TRIES; try++)); do
    sleep "$FRONTS_EVERY_S"
    rc=0
    restore "$dir" "$k" "$out" || rc=$?
  done
  why=$(sed -n 's/^cache-miss=//p' "$out")
  rm -f "$out"
  if [ "$rc" -eq 2 ]; then
    echo "::error::fleet-bin: runner ${RUNNER_NAME:-?} could not read the fronts for $short from the LAN registry $REGISTRY: $why. A runner that cannot reach the registry cannot run this job (ar-10617)."
    exit 1
  fi
  if [ "$rc" -ne 0 ]; then
    miss="the registry holds no fronts for $short ($k) after $(((FRONTS_TRIES - 1) * FRONTS_EVERY_S)) s."
    if [ "${FLEET_BIN_MERGE_BASE:-}" = true ]; then
      # A merge base can be older than main's tip, so a main run saving the tip's fronts does not restore its.
      echo "::error::fleet-bin: $miss Rerun the whole run (gh run rerun ${GITHUB_RUN_ID:-<id>}), not --failed: the image job then asks again and the base's fronts are built when the registry has none."
    else
      echo "::error::fleet-bin: $miss Nor does any of the $FRONTS_BACK first-parent commits before it on main. main-fronts.yml puts them there after each merge: read its runs on main, and rerun this job once one is green. A merge around the queue has none to copy: main-fronts.yml then starts tests.yml on main, and its run saves them."
    fi
    exit 1
  fi
  for f in "$@"; do
    "$dir/$REL/$f" --version || { echo "::error::fleet-bin: $f --version failed"; exit 1; }
  done
}

case "${1-}" in
  inputs) inputs "${2:-HEAD}" ;;
  fronts) front_paths ;;
  key) fronts_key "${2:-HEAD}" ;;
  ids) fronts_ids "${2:-HEAD}" list ;;
  base-key) [ $# -eq 2 ] || { echo "usage: fleet-bin.sh base-key <rev>" >&2; exit 2; }; base_key "$2" ;;
  fetch) [ $# -ge 2 ] || { echo "usage: fleet-bin.sh fetch <checkout> <front>..." >&2; exit 2; }; shift; fetch_fronts "$@" ;;
  *)
    echo "usage: fleet-bin.sh inputs [rev] | fronts | key [rev] | ids [rev] | base-key <rev> | fetch <checkout> <front>..." >&2
    exit 2
    ;;
esac
# Rust or bash: Bash: not agent system (CI and the worker image's build: a job or image-stage step, like the installer, that reads no agent store) | carried by: stays | system: none
