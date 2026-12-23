#!/usr/bin/env bash
# The Rust gate. Single entry point for `make -C tests test-rust` and the CI rust job,
# for the same reason lint.sh is shared: a gate that differs between local and CI gets
# ignored the first time it disagrees.
#
# WHY THIS EXISTS
# ---------------
# The crates in this repo (notes-cli, agent-panel, agent-web, hub-core, hub-tui, timebox) carry
# in-tree tests between them, and until this file NONE of them ran anywhere. The CI
# workflow had four jobs and zero cargo. The failure was silent in both directions:
# nothing ran the tests, and build_local_rust_tools() in the installer treats a build
# failure as non-fatal on purpose (so a broken install still proceeds), leaving the
# PREVIOUS binary on PATH. So a crate could stop compiling and the only symptom would be
# a tool that quietly kept behaving like an older version.
#
# THE GATES
# ---------
# cargo test and cargo fmt (--all for a workspace root, so timebox checks its member crates; a
# member of the .local/src workspace checks only itself) block on every run. cargo clippy blocks too, unless CLIPPY=0 (a local shortcut: CI never sets it, so a
# lint reds the pull request, not main). Clippy is a full second compile.
CLIPPY="${CLIPPY:-1}"
# RUST_TESTS=0 skips cargo test: .githooks/pre-push runs only the lint steps, the tests stay in CI.
RUST_TESTS="${RUST_TESTS:-1}"

# No `-e`: this script runs several gates over several crates and accumulates rc, so one
# failure must not abort the rest. That makes the explicit `|| exit` on cd load-bearing.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

# The pinned toolchain is ready when it is listed and its cargo, rustc, clippy and rustfmt all
# run. Listed alone is not enough: a runner image (ubuntu-24.04 20261103.629) lists 1.99.1 while
# rustup calls it partial, and installing over it while another install runs fails with
# "detected conflict". The list check comes first so the proxy never sees an unlisted toolchain,
# which a rustup that ignores RUSTUP_AUTO_INSTALL would download. `--toolchain-ready` answers
# only that, for tests that need the real toolchain (tests/unit/prepush_hook.bats); tests.yml's picks
# step reads a call of it in a fix's changed test file and runs fail-before in the rust stage.
toolchain_ready() {
  local tc
  tc="$(<tests/rust-toolchain)"
  command -v rustup >/dev/null 2>&1 && grep -q "^$tc" <<<"$(rustup toolchain list 2>/dev/null)" || return 1
  RUSTUP_AUTO_INSTALL=0 RUSTUP_TOOLCHAIN="$tc" bash -c \
    'cargo --version && rustc --version && cargo clippy --version && cargo fmt --version' >/dev/null 2>&1
}
if [ "${1:-}" = --toolchain-ready ]; then
  toolchain_ready
  exit
fi

# build_unit_of <crate dir> -> the build unit the crate gates in: the nearest directory at or above it whose
# Cargo.toml is a [workspace] (.local/src for its members, timebox for itself), else the crate's own
# dir. The members of one unit share one Cargo.lock and one target/, so they gate one after another
# in one job of the pool: two cargo runs on one target/ wait on its lock (ar-10965).
build_unit_of() {
  local d=$1
  while :; do
    if [ -f "$d/Cargo.toml" ] && grep -q '^\[workspace\]' "$d/Cargo.toml"; then
      printf '%s\n' "$d"
      return
    fi
    [ "$d" != "${d%/*}" ] || break
    d=${d%/*}
  done
  printf '%s\n' "$1"
}

# build_units <crate dir>... -> one line per build unit (build_unit_of), its crates space-separated, in the order
# each unit first appears. With no crate, every tracked crate's.
build_units() {
  local c u order=() i
  declare -A of=()
  [ $# -gt 0 ] || { mapfile -t c < <(tests/rust-crates.sh) && set -- "${c[@]}"; }
  for c in "$@"; do
    u=$(build_unit_of "$c")
    [ -n "${of[$u]+x}" ] || order+=("$u")
    of[$u]+="${of[$u]:+ }$c"
  done
  for i in "${order[@]}"; do printf '%s\n' "${of[$i]}"; done
}
# --units [crate dir...]: the units, for tests/docker.sh, which sizes the CI pool (RUST_JOBS) by them.
if [ "${1:-}" = --units ]; then
  shift
  build_units "$@"
  exit
fi

if ! command -v cargo >/dev/null 2>&1; then
  # Deliberately rc=0. Same contract as lint.sh's "NOT INSTALLED (skipped)": a machine
  # without a Rust toolchain is a supported state for a dotfiles repo, and the Stop hook
  # must not turn into a red gate on one. CI installs the toolchain, so CI still runs it.
  echo "rust: cargo NOT INSTALLED (skipped)"
  exit 0
fi

# One Rust version for every run, local and CI: tests/rust-toolchain. Each release adds
# clippy lints, so a gate on "whatever stable is installed" goes red when a runner image
# moves, on a commit that changed no Rust (main, 2026-11-13: clippy 0.1.99 in CI, 0.1.93
# here). Bump the file in a PR that fixes what the new version finds; it runs every crate.
RUSTUP_TOOLCHAIN="$(<tests/rust-toolchain)"
export RUSTUP_TOOLCHAIN
# A cargo with no rustup (a distro package) cannot honor the pin, so it fails here rather
# than checking with a different clippy. A ready toolchain is not installed again, so a push
# needs no network. An install holds a lock in RUSTUP_HOME and checks again once it has it: two
# installs of one toolchain at once corrupt it, and this machine pushes from many worktrees at
# once. The wait is bounded (10 min, more than a cold install takes) and says what it waits on.
if ! toolchain_ready; then
  lock="${RUSTUP_HOME:-$HOME/.rustup}/dotfiles-install.lock"
  if command -v flock >/dev/null 2>&1 && mkdir -p "${lock%/*}" && exec 9>"$lock"; then
    if ! flock -n 9; then
      echo "rust: waiting for another toolchain install ($lock)" >&2
      flock -w 600 9 || { echo "rust: gave up after 600s waiting on $lock" >&2; exit 1; }
    fi
  fi
  if ! toolchain_ready &&
    ! out=$(rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal -c clippy,rustfmt 2>&1 9>&-); then
    printf '%s\nrust: cannot install toolchain %s (tests/rust-toolchain)\n' "$out" "$RUSTUP_TOOLCHAIN" >&2
    exit 1
  fi
  exec 9>&-
fi

# Named crates (the CI pick, tests/pick.sh rust) or, with none, every tracked crate.
if [ $# -gt 0 ]; then
  CRATES=("$@")
else
  mapfile -t CRATES < <(tests/rust-crates.sh)
fi

# An empty list is a BROKEN GATE, not a clean tree -- the exact bug this whole file was
# written to close. Six crates are tracked; zero can only mean rust-crates.sh could not
# enumerate them, and exiting 0 here would report "clean" having compiled nothing. A pick that
# names no crate never calls this script (the CI picks job picks, and the rust job skips).
[ "${#CRATES[@]}" -gt 0 ] || {
  echo "rust: refusing to pass - the crate list came back EMPTY (see rust-crates.sh)" >&2
  exit 1
}

# RUST_JOBS: how many build units (build_unit_of) gate at once. One crate's build leaves most of a runner's cores idle
# (its own crate compiles alone at the end), and the CI rust job is the critical path of a picked
# run: 3 crates one after another were 197 s of a 284 s job (run 44958645304). CI sets it; a
# local push keeps the default, 1, because many worktrees push at once on this machine.
# On CI tests/docker.sh sets it from tests/cpus.sh, at most the picked units, with CARGO_BUILD_JOBS the share of CPUs per unit (ar-8475, ar-9048).
RUST_JOBS="${RUST_JOBS:-1}"
[[ "$RUST_JOBS" =~ ^[1-9][0-9]*$ ]] || { echo "rust: RUST_JOBS must be a positive integer, got '$RUST_JOBS'" >&2; exit 1; }

# Incremental state only helps a rebuild in place, and a gate checks each tree once: the pre-push
# target then shared by all worktrees (~/.cache/dotfiles-prepush/target) grew 204G of it in 13 days and took the
# workstation under 20% free (NodeDiskLow, 2026-12-02). CI already sets 0 (tests.yml, rust job).
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"

# gate_crate <dir> <ran file>: test, clippy and fmt one crate, appending each step it ran to the
# ran file. Exit 1 when any step failed; the other steps still run and report.
gate_crate() {
  local crate="$1" ranf="$2" name rc=0 all=()
  name="$(basename "$crate")"
  # --all on a member of the .local/src workspace would format every member, so only a root takes it.
  [ "$(build_unit_of "$crate")" != "$crate" ] || all=(--all)

  # --locked so CI fails on a stale Cargo.lock instead of silently resolving a newer
  # dependency than the one committed -- the lockfiles ARE tracked here.
  if [ "$RUST_TESTS" = 1 ]; then
    echo "test:$name" >>"$ranf"
    if cargo test --manifest-path "$crate/Cargo.toml" --locked --quiet; then
      echo "cargo test: $name PASSED"
    else
      echo "cargo test: $name FAILED" >&2
      rc=1
    fi
  fi

  # --all-targets so tests and benches are linted too, not just the bin/lib.
  if [ "$CLIPPY" = 1 ]; then
    echo "clippy:$name" >>"$ranf"
    if cargo clippy --manifest-path "$crate/Cargo.toml" --locked --all-targets --quiet -- -D warnings; then
      echo "cargo clippy: $name clean"
    else
      echo "cargo clippy: $name FAILED" >&2
      rc=1
    fi
  fi

  echo "fmt:$name" >>"$ranf"
  if cargo fmt "${all[@]}" --manifest-path "$crate/Cargo.toml" --check; then
    echo "cargo fmt: $name clean"
  else
    echo "cargo fmt: $name FAILED (run: cargo fmt ${all[*]}${all[*]:+ }--manifest-path $crate/Cargo.toml)" >&2
    rc=1
  fi
  return $rc
}

# gate_unit <crate dir>... <ran file>: gate_crate each crate of one unit in turn. Exit 1 when any failed.
gate_unit() {
  local ranf=${*: -1} c rc=0
  for c in "${@:1:$#-1}"; do gate_crate "$c" "$ranf" || rc=1; done
  return $rc
}

# A pool of one gates each unit in the foreground, its output live on stdout and stderr. A larger
# pool runs units in the background, each line streamed live under its crates' names, so a hung
# crate still shows its last line. A background job ignores SIGINT, so an interrupt kills the
# whole process group, cargo included. Each unit's status goes to a file, because `wait -n` frees
# a slot without saying which unit finished; bash older than 4.3 has no `wait -n` and waits for all.
mapfile -t UNITS < <(build_units "${CRATES[@]}")
out="$(mktemp -d)" || exit 1
trap 'rm -rf "$out"' EXIT
[ "$RUST_JOBS" = 1 ] || trap 'trap "" INT TERM; kill -TERM 0; exit 130' INT TERM
for i in "${!UNITS[@]}"; do
  read -ra unit <<<"${UNITS[$i]}"
  if [ "$RUST_JOBS" = 1 ]; then
    gate_unit "${unit[@]}" "$out/$i.ran"
    echo $? >"$out/$i.rc"
    continue
  fi
  while [ "$(jobs -rp | wc -l)" -ge "$RUST_JOBS" ]; do wait -n 2>/dev/null || wait; done
  label=$(for c in "${unit[@]}"; do basename "$c"; done | paste -sd+ -)
  (
    gate_unit "${unit[@]}" "$out/$i.ran" 2>&1 | sed -u "s|^|[$label] |"
    echo "${PIPESTATUS[0]}" >"$out/$i.rc"
  ) &
done
wait

rc=0
ran=()
for i in "${!UNITS[@]}"; do
  [ -f "$out/$i.ran" ] && mapfile -t -O "${#ran[@]}" ran <"$out/$i.ran"
  # No status file means the unit's subshell died before writing one: a failure, never a pass.
  [ "$(cat "$out/$i.rc" 2>/dev/null)" = 0 ] || rc=1
done

# Say what actually RAN, and name the crates -- lint.sh's argument applies here with
# teeth, because "rust: ok" over an empty or half-skipped crate list is precisely the
# silent success this gate replaces.
printf 'rust: %d crate(s): %s' "${#CRATES[@]}" "$(IFS=,; echo "${CRATES[*]}")"
printf '\n      ran %s' "$(IFS=,; echo "${ran[*]:-none}")"
[ "$CLIPPY" = 1 ] || printf '; clippy skipped (CLIPPY=0)'
[ "$RUST_TESTS" = 1 ] || printf '; tests skipped (RUST_TESTS=0)'
printf '\n'

exit $rc
