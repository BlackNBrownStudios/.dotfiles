#!/usr/bin/env bash
# The Rust gate. Single entry point for `make -C tests test-rust` and the CI rust job,
# for the same reason lint.sh is shared: a gate that differs between local and CI gets
# ignored the first time it disagrees.
#
# WHY THIS EXISTS
# ---------------
# The crates in this repo (the members of the .local/src workspace) carry
# in-tree tests between them, and until this file NONE of them ran anywhere. The CI
# workflow had four jobs and zero cargo. The failure was silent in both directions:
# nothing ran the tests, and build_local_rust_tools() in the installer treats a build
# failure as non-fatal on purpose (so a broken install still proceeds), leaving the
# PREVIOUS binary on PATH. So a crate could stop compiling and the only symptom would be
# a tool that quietly kept behaving like an older version.
#
# THE GATES
# ---------
# cargo test and cargo fmt (a member of the .local/src workspace checks only itself) block on every run. cargo clippy blocks too, unless CLIPPY=0 (a local shortcut, and the
# tests part of tests.yml's rust job, whose lint part runs clippy beside it, so a lint reds the pull request, not main). Clippy is a full second compile. The members of a workspace share
# one cargo test and one cargo clippy (cargo_runs); fmt takes each member alone.
CLIPPY="${CLIPPY:-1}"
# CLIPPY_PER_CRATE=1 runs clippy on each member alone, with only the features it declares. tests.yml sets it on every run but a pull request's.
CLIPPY_PER_CRATE="${CLIPPY_PER_CRATE:-0}"
# RUST_TESTS=0 skips cargo test: .githooks/pre-push and the rust job's lint part run only the lint steps.
RUST_TESTS="${RUST_TESTS:-1}"
# MAC_CHECK=1 also type-checks the crates for macOS, where the mac-mini builds them: a Linux-only module used with no
# cfg compiled here and held its checkout for hours (ar-13239). It needs no linker, so Linux runs it; the symbols only a
# link misses are tests/lint.sh rule 19's. tests.yml sets it wherever clippy runs; a push leaves it out, as it is a second compile.
MAC_CHECK="${MAC_CHECK:-0}"
MAC_TARGET=aarch64-apple-darwin # tests/Dockerfile's rust stage has its std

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
# Cargo.toml is a [workspace] (.local/src for its members), else the crate's own
# dir. The members of one unit share one Cargo.lock and one target/, so they gate in one job
# of the pool: two cargo runs on one target/ wait on its lock (ar-10965).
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

# default_on <crate dir>: its [features] has a default that is not empty.
default_on() {
  [ -f "$1/Cargo.toml" ] && awk '/^\[/ { s = $0 } s == "[features]" && /^default *=/ && !/\[ *\]/ { f = 1 } END { exit !f }' "$1/Cargo.toml"
}

# cargo_runs <crate dir>... -> the crates of one build unit, one line per cargo test and clippy. Members share a
# run: cargo unifies their features, so a crate they all use builds once, and it builds what it can at once. One
# test run per member built fleet's lib 6 times and hub-core's 4, up to 17 min of a 20 min job (ar-11425). A member
# with default features runs alone: a shared run would turn them on for the members that turn them off
# (hub-core refuses to compile with fleet's `front`). So does a crate that is its own unit.
# In a shared run a member can use a feature only another one turns on; CLIPPY_PER_CRATE=1 catches that.
cargo_runs() {
  local c shared=() alone=()
  for c in "$@"; do
    if [ "$(build_unit_of "$c")" = "$c" ] || default_on "$c"; then alone+=("$c"); else shared+=("$c"); fi
  done
  [ ${#shared[@]} -eq 0 ] || printf '%s\n' "${shared[*]}"
  [ ${#alone[@]} -eq 0 ] || printf '%s\n' "${alone[@]}"
}

# packages <crate dir>... -> `-p <name>` for each, by its [package] name (notes-cli's is notes).
packages() {
  local c n
  for c in "$@"; do
    n=$(awk '/^\[/ { s = $0 } s == "[package]" && /^name *=/ { gsub(/^name *= *"|".*$/, ""); print; exit }' "$c/Cargo.toml")
    [ -n "$n" ] || { echo "rust: no [package] name in $c/Cargo.toml" >&2; return 1; }
    printf -- '-p %s ' "$n"
  done
}

# --packages <crate dir> <picked crate dir>...: the `-p` args of the run that tested the first among the
# picked, for a later cargo call on it (tests.yml's phone and Tilecast steps): another selection has other
# features, so it would build the shared crates again.
if [ "${1:-}" = --packages ]; then
  want=${2:-}
  shift 2
  while read -ra unit; do
    while read -ra run; do
      case " ${run[*]} " in *" $want "*) packages "${run[@]}"; exit ;; esac
    done < <(cargo_runs "${unit[@]}")
  done < <(build_units "$@")
  echo "rust: $want is not among the picked crates" >&2
  exit 1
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

# Named crates (the pre-push hook's changed crates, tests/rust-changed.sh) or, with none, every tracked crate.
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

# PROBE (ar-13094), dropped before landing: every 2024 finding, compressed into the log. The lint part lints on
# 2024, the tests part on 2021 with the migration lints, side by side.
probe() { # <name> <clippy lints...>
  local name=$1 r i=0 o t
  shift
  while read -ra r; do
    i=$((i + 1))
    read -ra p <<<"$(packages "${r[@]}")"
    for t in "" "$MAC_TARGET"; do
      o=/tmp/$name-$i${t:+-mac}
      cargo clippy --manifest-path .local/src/Cargo.toml "${p[@]}" ${t:+--target "$t"} --locked --keep-going --all-targets --all-features --message-format=json -- "$@" >"$o.json" 2>"$o.err"
      echo "probe $name $i $t rc=$?"
      grep '"reason":"compiler-message"' "$o.json" >"$o.msgs"
    done
  done < <(cargo_runs "${CRATES[@]}")
  echo "PROBE-BEGIN $name"
  (cd /tmp && tar -czf - "$name"-*.msgs "$name"-*.err) | base64 -w 4000
  echo "PROBE-END $name"
}
if [ "$RUST_TESTS" = 1 ]; then
  sed -i 's/^edition = "2024"/edition = "2021"/' .local/src/Cargo.toml
  probe compat -W rust-2024-compatibility
else
  probe e2024
fi
exit 1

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

# cargo_step <name> <label> <pass word> <cargo args>...: one cargo command of a run, noted in $ranf (gate_unit's).
cargo_step() {
  local name=$1 label=$2 word=$3
  shift 3
  echo "$name:$label" >>"$ranf"
  if cargo "$name" "$@"; then
    echo "cargo $name: $label $word"
  else
    echo "cargo $name: $label FAILED" >&2
    return 1
  fi
}

# labels <crate dir>... -> their names joined by +
labels() { local c; for c in "$@"; do basename "$c"; done | paste -sd+ -; }

# gate_run <crate dir>...: test and clippy the crates of one cargo run together (or clippy each alone when
# CLIPPY_PER_CRATE=1), then fmt each alone. Exit 1 when any step failed; the other steps still run and report.
gate_run() {
  local label rc=0 args=(--manifest-path "$1/Cargo.toml") p c all
  label=$(labels "$@")
  if [ $# -gt 1 ]; then
    p=$(packages "$@") || return 1
    read -ra p <<<"$p"
    args=(--manifest-path "$(build_unit_of "$1")/Cargo.toml" "${p[@]}")
  fi

  # --locked so CI fails on a stale Cargo.lock instead of silently resolving a newer
  # dependency than the one committed -- the lockfiles ARE tracked here. --no-fail-fast so one
  # crate's failed test does not hide another's. A crate that does not compile still stops the
  # tests of the whole run (cargo test has no --keep-going); clippy below then names each such crate.
  if [ "$RUST_TESTS" = 1 ]; then
    cargo_step test "$label" PASSED "${args[@]}" --locked --quiet --no-fail-fast || rc=1
  fi

  if [ "$CLIPPY" = 1 ]; then
    if [ "$CLIPPY_PER_CRATE" = 1 ]; then
      # One crate per clippy: checks each member, tests included, on its own. --all-features so code behind an
      # opt-in feature (agent-core's md and cli) is linted too; a dependent's clippy lints only its own code.
      for c in "$@"; do
        cargo_step clippy "$(basename "$c")" clean --manifest-path "$c/Cargo.toml" --locked --all-targets --all-features --quiet -- -D warnings || rc=1
      done
    else
      # Shared clippy across the group's packages: avoids re-checking shared workspace crates per member.
      # --all-targets so tests and benches are linted too, not just the bin/lib; --all-features as above.
      cargo_step clippy "$label" clean "${args[@]}" --locked --all-targets --all-features --quiet -- -D warnings || rc=1
    fi
  fi

  if [ "$MAC_CHECK" = 1 ]; then
    cargo_step check "$label ($MAC_TARGET)" clean "${args[@]}" --locked --target "$MAC_TARGET" --quiet || rc=1
  fi

  for c in "$@"; do
    # --all on a member of the .local/src workspace would format every member, so only a root takes it.
    all=()
    [ "$(build_unit_of "$c")" != "$c" ] || all=(--all)
    cargo_step fmt "$(basename "$c")" clean "${all[@]}" --manifest-path "$c/Cargo.toml" --check ||
      { echo "  run: cargo fmt ${all[*]}${all[*]:+ }--manifest-path $c/Cargo.toml" >&2; rc=1; }
  done
  return $rc
}

# gate_unit <crate dir>... <ran file>: each cargo run of one unit in turn. Exit 1 when any failed.
gate_unit() {
  local ranf=${*: -1} runs r run rc=0
  mapfile -t runs < <(cargo_runs "${@:1:$#-1}")
  for r in "${runs[@]}"; do
    read -ra run <<<"$r"
    gate_run "${run[@]}" || rc=1
  done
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
  label=$(labels "${unit[@]}")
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
