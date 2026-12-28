#!/usr/bin/env bash
# fleet-bin.sh - the fleet fronts tests.yml's queue-bin builds, kept in the LAN registry for jobs
# that cannot build them (ar-9054): the private repo's gate-guard and ledger jobs run on light pods
# with no rust image and a 5 minute budget.
#
#   fleet-bin.sh inputs              what the fronts build from, one path a line (files and folders)
#   fleet-bin.sh fronts              the front binaries, one path a line
#   fleet-bin.sh key [rev]           the cache key of rev's fronts (default HEAD), from git object ids
#   fleet-bin.sh base-key <rev>      the key rev's own fleet-bin.sh gives rev, the one queue-bin-save saved
#                                    rev's fronts under even when this checkout edits the inputs
#   fleet-bin.sh fetch <checkout> <front>...
#                                    env REGISTRY, PASSWORD: restore the checkout HEAD's fronts from
#                                    the registry and check each named front's --version against it
#   fleet-bin.sh held <checkout>     env REGISTRY, PASSWORD: exit 0 when the registry holds the checkout
#                                    HEAD's fronts whole, 1 when it holds none, 3 when it cannot be read
#
# The key hashes the git ids of the inputs, not their bytes, so a blob:none sparse checkout (the
# private jobs' view of this repo) computes the same key as queue-bin-save's text-only one. That job saves
# under it on every run that is not a pull request, merge_group included, so the tree that lands on
# main is in the registry before the Forgejo mirror shows it. A fetch takes the exact key or fails:
# a nearby build would carry other bash than the checkout's, and the front's --version refuses that.
# A merge around the queue (unjam's bypass, agent-land --outage, the GitHub UI) has no merge_group run,
# so main-fronts.yml asks `held` on each push to main and on a miss starts tests.yml there (ar-11871).
# Callers: tests.yml (queue-bin's paths, queue-bin-save's key and save, picks' fail-before-base, the pick jobs' base-key), main-fronts.yml (held) and action.yml beside this.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REL=.local/src/target/release

inputs() {
  # The toolchain, image and cargo settings the build runs with, the crates (unit/ci_bin_keys.bats
  # checks every file they embed or build.rs reads is covered), and each outside path
  # tests/rust-inputs.txt lists for them (unit/ci_front_inputs.bats).
  printf '%s\n' tests/rust-toolchain tests/Dockerfile tests/cargo-ci.env \
    .local/src/Cargo.toml .local/src/Cargo.lock \
    .local/src/agent-core .local/src/project-map .local/src/fleet .local/src/agent-usage \
    .local/src/fleet-bench .local/src/fleet-dispatch .local/src/judge-eval .local/src/release-state \
    .config/agent-stores/stores.json .local/lib/board-keys.sh .local/lib/plan-phases.sh .local/lib/human-ask.sh .local/lib/end-reasons.conf .local/lib/chain-kpis.conf .local/lib/agent-proof.sh .local/lib/judge.sh \
    .local/src/agent-run/lib/budget.sh .local/src/agent-run/lib/calls.sh .local/src/tmux/panel-palette.sh .local/src/tmux/lib/worktree-repo.sh \
    .local/lib/test-pick.sh .local/lib/triage-routes.sh .local/lib/fleet-hosts.sh .local/lib/main-state.sh .local/lib/fleet-worker-panel.sh \
    .local/lib/dotfiles-repos.sh .local/lib/pr-ci.sh .local/lib/scratch.sh \
    .config/agent-panel .config/machine-mode/modes .config/machine-mode/levels .local/src/docs/capabilities.md \
    .config/priority/priorities.json tests/fixtures/flow/flow.json .config/fleet-bench/canary-harvest.json \
    tests/fixtures/time-use-commands.tsv tests/fixtures/typed-prompts.tsv
}

front_paths() { printf "$REL/%s\n" agent-queue agent-land agent-usage claude-acct agent-ask day-log fleet-bench fleet-dispatch fleet-sessions judge-eval fleet-forge fleet-shepherd agent-core agentctl-session-outcomes release-state; }

# fronts_key <rev>: an input missing at rev hashes as missing, so adding it later moves the key.
fronts_key() {
  local rev=$1 p id sum
  git rev-parse -q --verify "$rev^{commit}" >/dev/null || { echo "fleet-bin: $rev is not a commit here" >&2; return 1; }
  sum=$({
    uname -m
    while read -r p; do
      id=$(git rev-parse -q --verify "$rev:$p") || id=missing
      echo "$p $id"
    done < <(inputs)
  } | sha256sum | cut -c1-32)
  echo "fleet-bin-$sum"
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

# registry_fronts <mode> <dir> <key>: cargo-cache.sh's lookup or restore (into dir) of the fronts under key.
# Exit 0 on the exact copy, 1 when the registry holds none, 3 when it could not be read, the why then in
# $miss_why.
miss_why=
registry_fronts() {
  local mode=$1 dir=$2 k=$3 out rc=0
  out=$(mktemp "${RUNNER_TEMP:-/tmp}/fleet-bin.XXXXXX")
  CACHE_NAME=fleet-bin CACHE_DIR=$dir KEY=$k RESTORE_KEYS='' GITHUB_OUTPUT=$out "$here/../cargo-cache/cargo-cache.sh" "$mode" || rc=$?
  miss_why=$(sed -n 's/^cache-miss=//p' "$out")
  if grep -qx cache-hit=true "$out"; then
    rm -f "$out"
    return 0
  fi
  rm -f "$out"
  [ "$rc" -eq 0 ] || miss_why=${miss_why:-cargo-cache.sh $mode exited $rc}
  [ -z "$miss_why" ] || return 3
  return 1
}

fetch_fronts() {
  local dir=$1 k f rc=0
  shift
  [ $# -gt 0 ] || { echo "usage: fleet-bin.sh fetch <checkout> <front>..." >&2; exit 2; }
  : "${REGISTRY:?}" "${PASSWORD:?}"
  k=$(cd "$dir" && fronts_key HEAD)
  registry_fronts restore "$dir" "$k" || rc=$?
  case $rc in
    0) ;;
    3)
      echo "::error::fleet-bin: runner ${RUNNER_NAME:-?} could not read the fronts for $(git -C "$dir" rev-parse --short HEAD) from the LAN registry $REGISTRY: $miss_why. A runner that cannot reach the registry cannot run this job (ar-10617)."
      exit 1
      ;;
    *)
      echo "::error::fleet-bin: the registry holds no fronts for $(git -C "$dir" rev-parse --short HEAD) ($k). queue-bin-save puts them there on every tests.yml run that is not a pull request (merge_group, the schedule), and main-fronts.yml starts one on main after a merge around the queue; a workflow_dispatch run on main does it now."
      exit 1
      ;;
  esac
  for f in "$@"; do
    "$dir/$REL/$f" --version || { echo "::error::fleet-bin: $f --version failed (exit 3 is a build of other bash than this checkout's)"; exit 1; }
  done
}

# held <checkout>: whether the registry holds the checkout HEAD's fronts whole. Exit 0 yes, 1 no, 3 it could
# not be read (an empty REGISTRY or PASSWORD too: a 1 there would start a run that cannot save). A lookup
# that answers tells a readable registry from a dead one; a restore into scratch follows it, since a tag
# whose layer does not unpack fails fetch too, so that is a 1, which queue-bin-save then saves again.
# main-fronts.yml asks it of main's new tip (ar-11871).
held_fronts() {
  local dir=$1 k sha scratch rc=0
  sha=$(git -C "$dir" rev-parse --short HEAD)
  if [ -z "${REGISTRY-}" ] || [ -z "${PASSWORD-}" ]; then
    echo "::error::fleet-bin: REGISTRY and PASSWORD must both be set to ask the LAN registry for the fronts of $sha"
    return 3
  fi
  k=$(cd "$dir" && fronts_key HEAD)
  scratch=$(mktemp -d "${RUNNER_TEMP:-/tmp}/fleet-bin-held.XXXXXX")
  registry_fronts lookup "$scratch" "$k" || rc=$?
  if [ "$rc" -eq 0 ]; then
    registry_fronts restore "$scratch" "$k" || { rc=1; echo "fleet-bin: the copy for $k did not restore: $miss_why"; }
  fi
  rm -rf "$scratch"
  case $rc in
    0) echo "fleet-bin: the registry holds the fronts for $sha ($k)" ;;
    1) echo "fleet-bin: the registry holds no fronts for $sha ($k)" ;;
    *) echo "::error::fleet-bin: runner ${RUNNER_NAME:-?} could not read the fronts of $sha from the LAN registry $REGISTRY: $miss_why" ;;
  esac
  return "$rc"
}

case "${1-}" in
  inputs) inputs ;;
  fronts) front_paths ;;
  key) fronts_key "${2:-HEAD}" ;;
  base-key) [ $# -eq 2 ] || { echo "usage: fleet-bin.sh base-key <rev>" >&2; exit 2; }; base_key "$2" ;;
  held) [ $# -eq 2 ] || { echo "usage: fleet-bin.sh held <checkout>" >&2; exit 2; }; held_fronts "$2" ;;
  fetch) [ $# -ge 2 ] || { echo "usage: fleet-bin.sh fetch <checkout> <front>..." >&2; exit 2; }; shift; fetch_fronts "$@" ;;
  *)
    echo "usage: fleet-bin.sh inputs | fronts | key [rev] | base-key <rev> | held <checkout> | fetch <checkout> <front>..." >&2
    exit 2
    ;;
esac
