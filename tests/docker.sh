#!/usr/bin/env bash
# Run the test suite inside the disposable container defined by tests/Dockerfile.
#
# This is the ONLY supported way to run the tmux UI tier. See the long comment at the top
# of the Dockerfile for why: tmux's env-var isolation fails silently, so the UI tier is
# gated on being inside this container and refuses to run on a real machine.
#
# Usage:
#   ./docker.sh                     # the full suite (unit + integ + ui)
#   ./docker.sh test-ui-inner       # just the tmux UI tier
#   ./docker.sh test-fast           # unit + integ, inside the container
#   ./docker.sh --shell             # interactive shell in the image, for debugging
#   TMUX_REF=3.4 ./docker.sh        # sweep a different tmux
#   TMUX_STOCK=1 ./docker.sh ...    # 3.8 without .local/src/tmux/patched: a negative control
#   ./docker.sh --image             # print the image tag and exit (CI keys its image cache on it)
#   ./docker.sh --build             # build the image if it is missing, and exit
#   ./docker.sh --run <cmd> [args]  # one command in the image, from the repo root (CI's cargo builds)
#   DOCKER_NETWORK=bridge ./docker.sh test-rust   # a run that needs the network (crates, npm)
#   TEST_IMAGE_KIND=lean ./docker.sh ...          # a smaller image: lean, editors, rust, browser or full (the default); see below
#
# Run inside the image (a CI job-pod job), it runs the target or --run command in place.
#
# The argument is a make target run INSIDE the container, so it must be an -inner
# target. `./docker.sh test-ui` looks right and is not: the Makefile's test-ui is the
# HOST entry point and re-invokes this script, which then fails with "docker not found"
# from inside the container. Use test-ui-inner, or `make test-ui` from the host.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"

TMUX_REF="${TMUX_REF:-3.8}"
TMUX_STOCK="${TMUX_STOCK:-}"
FZF_REF="${FZF_REF:-0.74.1}"
RUST_TOOLCHAIN="$(<"$HERE/rust-toolchain")"
# The phone render harness's playwright-core (tests/agent-web/phone/render.mjs). Bump it here.
PLAYWRIGHT_CORE=1.62.1
CONTEXT="$REPO/.local/src/tmux/patched"
DOCKER="${DOCKER:-docker}"
# The suite needs no network; a run that fetches crates or npm packages asks for it by name.
DOCKER_NETWORK="${DOCKER_NETWORK:-none}"

# The image comes in five sizes, the Dockerfile's stages: lean (no CI job loads it alone),
# editors (lean plus bun and nvim: the fast shards and lint), rust
# (editors plus the toolchain: queue-bin's builds), browser (plus chromium: no job, the base of every
# tmux version's full) and full (plus tmux and fzf: the ui and rust jobs, and every local run). A CI job takes the smallest stage that has what it runs, as its
# job container or by TEST_IMAGE_KIND, because a node pulls and unpacks each stage its jobs take
# (ar-5632). Each kind has its own tag, so its own cache entry and its own present check.
KIND="${TEST_IMAGE_KIND:-full}"
case "$KIND" in
  lean | editors | rust | browser | full) ;;
  *) echo "docker.sh: TEST_IMAGE_KIND is lean, editors, rust, browser or full, not '$KIND'" >&2; exit 2 ;;
esac
# The full image's tag has no kind in it: it is the one a local run and every older note know.
KIND_TAG="${KIND}-"
[ "$KIND" != full ] || KIND_TAG=

# One build identity: the default tag ends in a hash of everything the image is built from
# (the Dockerfile, the context and the build args its stages take), so an image already present
# under that tag is that build and is not built again. CI restores it from the Actions cache keyed on
# the same tag (.github/actions/test-image). An image named by COCKPIT_TEST_IMAGE carries no
# hash, so it is always built.
# A pin goes into the hash of the stage that takes it and the ones above, never below: with tmux in every
# tag the drift sweep's tmux 3.4 build found no rust stage to start from and built all of them past the
# job's limit (run 53247776139; ar-10108).
FULL_REFS="tmux${TMUX_REF}${TMUX_STOCK:+-stock}-fzf${FZF_REF}-"
[ "$KIND" = full ] || FULL_REFS=
build_hash() {
  {
    cat "$HERE/Dockerfile"
    (cd "$CONTEXT" && find -L . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum)
    case "$KIND" in rust | browser | full) printf '%s\n' "$RUST_TOOLCHAIN" ;; esac
    case "$KIND" in browser | full) printf '%s\n' "$PLAYWRIGHT_CORE" ;; esac
    [ "$KIND" != full ] || printf '%s\n' "$TMUX_REF" "$TMUX_STOCK" "$FZF_REF"
  } | sha256sum | cut -c1-12
}
if [ -n "${COCKPIT_TEST_IMAGE:-}" ]; then
  IMAGE="$COCKPIT_TEST_IMAGE"
else
  IMAGE="cockpit-tests:${KIND_TAG}${FULL_REFS}$(build_hash)"
fi

if [ "${1:-}" = "--image" ]; then
  echo "$IMAGE"
  exit 0
fi

# On CI every cargo run takes the settings in tests/cargo-ci.env (the cargo cache key hashes that
# file), exported here, before the in-place branch below, and passed into a docker run by name.
CARGO_CI_VARS=()
if [ -n "${CI:-}" ]; then
  set -a
  # shellcheck source=cargo-ci.env
  . "$HERE/cargo-ci.env"
  set +a
  mapfile -t CARGO_CI_VARS < <(sed -n 's/^\([A-Z_][A-Z0-9_]*\)=.*/\1/p' "$HERE/cargo-ci.env")
fi

# On CI every cargo run here takes the CPUs the run may use (tests/cpus.sh), not nproc: a runner
# pod books 370m and sees the host's 24-32 cores, so cargo's own default ran 24-32 rustc in it
# (ar-5586 for bats, ar-8475 for cargo). CARGO_BUILD_JOBS is the rustc jobs of one cargo and
# RUST_JOBS the crates tests/rust.sh gates at once, so the crate gate (test-rust) splits the CPUs
# between the two and a --run is one cargo with all of them (and no RUST_JOBS: tests.yml's
# fail-before step runs bats through --run, and rust_gate.bats expects the default pool of 1).
# Set before the in-place branch below, which passes nothing through. A caller's own value stays,
# if it is a positive integer without a leading zero (the shell reads 08 as octal).
# The crate gate gates as many build units at once as the run has CPUs, never more than its picked
# crates make (its CRATES= argument; none means every crate; tests/rust.sh --units: the .local/src
# workspace is one), and gives each cargo its share of the CPUs, so one unit on a
# 4-CPU runner builds with 4 rustc. The CI rust job runs on a 4-core hosted runner (tests.yml), so
# cpus.sh reads 4 there (ar-9048, after ar-8963's floor of 4 crates on a pod that booked 1).
if [ -n "${CI:-}" ] && { [ "${1:-}" = "--run" ] || [ "${1:-}" = "test-rust" ]; }; then
  cpus="$("$HERE/cpus.sh")"
  if [ "$1" = "test-rust" ]; then
    c=()
    for a in "$@"; do
      case $a in CRATES=*) read -ra c <<<"${a#CRATES=}" ;; esac
    done
    picked=$("$HERE/rust.sh" --units ${c[@]+"${c[@]}"} | grep -c .) || picked=0
    [[ "${RUST_JOBS:-}" =~ ^[1-9][0-9]*$ ]] || RUST_JOBS=$((picked > 0 && picked < cpus ? picked : cpus))
    [[ "${CARGO_BUILD_JOBS:-}" =~ ^[1-9][0-9]*$ ]] || CARGO_BUILD_JOBS=$(((cpus + RUST_JOBS - 1) / RUST_JOBS))
    export RUST_JOBS
  else
    [[ "${CARGO_BUILD_JOBS:-}" =~ ^[1-9][0-9]*$ ]] || CARGO_BUILD_JOBS="$cpus"
  fi
  export CARGO_BUILD_JOBS
fi

# Already inside the image (its ENV sets COCKPIT_TEST_DISPOSABLE): a tests.yml job whose job
# container is the image runs here, in the job pod the node's containerd started from it, so the
# node keeps one copy where every dind pod loaded its own (ar-6016). The run is what `docker run`
# below would do, in place: the image's entrypoint gives this uid a passwd entry, and CI keeps its
# cargo registry in the checkout. The step's env and the job pod's CI_CPU_MILLI are already this
# environment, so nothing is passed through. The image's marker alone could be exported on a real
# host (tests/Dockerfile), so this also wants GITHUB_ACTIONS, which a docker run never gets.
if [ -n "${COCKPIT_TEST_DISPOSABLE:-}" ] && [ -n "${GITHUB_ACTIONS:-}" ]; then
  case "${1:-}" in
    --build) exit 0 ;;
    --shell) echo "docker.sh: already in the test image" >&2; exit 2 ;;
  esac
  [ -x "$HERE/vendor/bats-core/bin/bats" ] || "$HERE/bootstrap.sh"
  [ -z "${CI:-}" ] || export CARGO_HOME="$REPO/.cargo-ci"
  cd "$REPO"
  if [ "${1:-}" = "--run" ]; then
    shift
    [ $# -gt 0 ] || { echo "docker.sh: --run needs a command" >&2; exit 2; }
    exec /usr/local/bin/test-entry "$@"
  fi
  exec /usr/local/bin/test-entry make -C tests "${@:-test-container}"
fi

command -v "$DOCKER" >/dev/null 2>&1 || {
  echo "docker not found. Install it, or run only the tmux-free tiers: make -C tests test-fast" >&2
  exit 1
}
"$DOCKER" info >/dev/null 2>&1 || {
  echo "cannot talk to the docker daemon (is it running, and are you in the docker group?)" >&2
  exit 1
}

# Vendor bats on the HOST, before the container starts, so the container itself needs no
# network. Cloning inside would also write into the bind mount as a different UID.
[ -x "$HERE/vendor/bats-core/bin/bats" ] || "$HERE/bootstrap.sh"

if [ -z "${COCKPIT_TEST_IMAGE:-}" ] && "$DOCKER" image inspect "$IMAGE" >/dev/null 2>&1; then
  echo "==> image $IMAGE (present, not rebuilt)"
else
  echo "==> image $IMAGE ($KIND, tmux $TMUX_REF, fzf $FZF_REF)"
  # The context is the patch directory: the one thing the image copies.
  # --pull: a newer debian base under the same tag rebuilds every layer, apt included, so a
  # host's layer cache cannot carry last week's packages into this week's image.
  # A hosted fast shard builds its own image, so one transient docker.io 502 pulling a stage
  # must not eject its otherwise green merge group (run 50696578422, shellcheck; ar-10931).
  # Only a registry fault is retried: a real build error fails on its first try, never rerun.
  # The build's stderr streams to the log as before and is kept to match the fault on. A retry
  # keeps the layers already built, and is a warning on the run's summary, so a registry that
  # keeps failing is seen, not absorbed.
  # TEST_IMAGE_BASE=<stage>=docker-image://<ref> (the test-image action) takes that Dockerfile stage
  # from a built image, so the stages up to it are not built again.
  base_args=()
  [ -z "${TEST_IMAGE_BASE:-}" ] || base_args=(--build-context "$TEST_IMAGE_BASE")
  build_tries=3
  build_transient='502 Bad Gateway|503 Service Unavailable|504 Gateway Time-?out|TLS handshake timeout|i/o timeout|connection reset by peer'
  for attempt in $(seq "$build_tries"); do
    rc=0
    build_err=$("$DOCKER" build --pull "${base_args[@]}" \
      --build-arg "TMUX_REF=$TMUX_REF" \
      --build-arg "TMUX_STOCK=$TMUX_STOCK" \
      --build-arg "FZF_REF=$FZF_REF" \
      --build-arg "RUST_TOOLCHAIN=$RUST_TOOLCHAIN" \
      --build-arg "PLAYWRIGHT_CORE=$PLAYWRIGHT_CORE" \
      --target "$KIND" -t "$IMAGE" -f "$HERE/Dockerfile" "$CONTEXT" 2>&1 >/dev/null | tee /dev/stderr) || rc=$?
    [ "$rc" -ne 0 ] || break
    [ "$attempt" -lt "$build_tries" ] && grep -qiE "$build_transient" <<<"$build_err" || exit "$rc"
    echo "${GITHUB_ACTIONS:+::warning::}docker.sh: image build attempt $attempt of $build_tries hit a registry fault (rc $rc); retrying" >&2
    sleep "${BUILD_RETRY_DELAY:-5}"
  done
  # A new hash leaves the old image tagged, and prune skips tagged images, so drop this
  # kind's (the full one's tmux/fzf pair's) older builds here. One another run is still using stays.
  if [ -z "${COCKPIT_TEST_IMAGE:-}" ]; then
    "$DOCKER" image ls --format '{{.Repository}}:{{.Tag}}' cockpit-tests | grep -F "${IMAGE%-*}-" |
      grep -vxF "$IMAGE" | xargs -r "$DOCKER" rmi >/dev/null 2>&1 || true
  fi
fi
[ "${1:-}" = "--build" ] && exit 0

# --network none      the default (DOCKER_NETWORK above): nothing can phone home
# --init              reap orphans. A crashed test can leave fzf/tmux children behind, and
#                     without an init as PID 1 they survive as zombies inside the run.
# --user host:uid     artifacts land owned by the developer instead of root. That UID has no
#                     passwd entry in the image, so USER is passed and the image's entrypoint
#                     adds one under that name (tests/Dockerfile).
# --rm                nothing persists but what is written into the bind mount
# --shm-size          chromium (the phone render harness) runs out of docker's 64 MB /dev/shm
# --tmpfs             /tmp, where every bats sandbox and HOME live, is memory, so a test's writes
#                     and fsyncs never touch the disk. On a pool node the container start and
#                     every test waited on that disk, shared by dozens of pods (ar-5740, the note
#                     in tests.yml). exec because the sandboxes run their stubs from there; HOME
#                     (/tmp/testhome, the image's) gets its own, as /tmp's hides the image's dir.
#                     It is memory charged to the job, so each has a size: a test past it fails
#                     on ENOSPC rather than the pod on OOM. The largest known writer is
#                     dotfiles_deploy's copy of the tracked text tree (about 30 MB), and the
#                     rust job's tilecast-schema.sh npm ci, its tree in /tmp and cache in HOME.
tmpfs_opts=rw,exec,nosuid,nodev,mode=1777
run_args=(
  --rm --init
  --network "$DOCKER_NETWORK"
  --user "$(id -u):$(id -g)"
  --env "USER=$(id -un)"
  --shm-size 1g
  --tmpfs "/tmp:$tmpfs_opts,size=1g"
  --tmpfs "/tmp/testhome:$tmpfs_opts,size=1g"
  --volume "$REPO:/work"
  --workdir /work
)
# In CI the cargo registry goes in the checkout, so it outlives the container and actions/cache
# keeps it. A local run leaves it in the container, so no worktree grows a registry of its own.
[ -n "${CI:-}" ] && run_args+=(--env CARGO_HOME=/work/.cargo-ci)

# Git WORKTREE support. In a worktree, `.git` is a FILE containing
# `gitdir: /path/to/main/.git/worktrees/<name>`, which lives OUTSIDE this bind mount - so
# `git ls-files` inside the container fails and the lint gate would see zero files. Mount
# the main repo's .git at the same absolute path the pointer names, so the indirection
# resolves. Read-only: the tests never need to write to git.
if [ -f "$REPO/.git" ]; then
  main_gitdir="$(git -C "$REPO" rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
  if [ -n "$main_gitdir" ] && [ -d "$main_gitdir" ]; then
    run_args+=(--volume "$main_gitdir:$main_gitdir:ro")
    echo "==> worktree detected; also mounting $main_gitdir (ro) so git resolves"
  fi
fi
# The host's settings a run reads, each only when set. Passed through empty, BATS_FLAGS would
# override the Makefile's `BATS_FLAGS ?=` default -- make treats a set-but-empty environment
# variable as a definition -- silently dropping --print-output-on-failure.
# CI turns a missing prerequisite (the agent-panel build session_send.bats drives) from a skip
# into a failure, so a red cannot hide as a skip there. JUNIT=1 writes the JUnit reports CI
# uploads (tests/Makefile). RUST_JOBS and CARGO_BUILD_JOBS are cargo's (tests/rust.sh; set above on CI), as is each
# name in tests/cargo-ci.env (CARGO_CI_VARS, CI only).
# CI_CPU_MILLI is the runner pod's CPU request: the container sees the host's cores, so tests/cpus.sh needs it.
# SHARD_DEADLINE is the epoch second a full-run fast shard stops its bats run (tests/Makefile test-files),
# SHARD_TREE_AT the one a fast shard still running prints its process tree at (tests/run-bats.sh),
# LINT_DEADLINE the one the lint job's shellcheck pass stops at (tests/lint.sh shellcheck_batch), LINT_PR_TITLE
# the pull request's title rule 16 reads, GITHUB_EVENT_NAME the event that tells lint.sh HEAD is a PR merge (lint_base).
# UI_FILES is the ui files to run, relative to tests/ (tests/Makefile test-ui-inner).
# No path goes through: the checkout is /work in here and elsewhere in a CI job container, so a path
# is passed relative to the checkout's root.
# Each goes by name alone, so docker reads the value from this environment and a token never
# sits in the docker command line.
for v in BATS_FLAGS CI CI_CPU_MILLI GITHUB_EVENT_NAME JUNIT RUST_JOBS CARGO_BUILD_JOBS LINT_DEADLINE LINT_PR_TITLE SHARD_DEADLINE SHARD_TREE_AT UI_FILES "${CARGO_CI_VARS[@]}"; do
  [ -n "${!v:-}" ] && export "${v?}" && run_args+=(--env "$v")
done

if [ "${1:-}" = "--shell" ]; then
  shift
  exec "$DOCKER" run -it "${run_args[@]}" "$IMAGE" bash "$@"
fi

# One command in a new container. In CI the container is started detached and the command runs in
# it by docker exec, so the step ends when the command does. A container's exit unmounts its layer,
# a sync of the node's disk, and --rm then deletes it: on a pool node busy with writeback that took
# up to 6 minutes after every test had passed (run 45684648964, ar-5740). Removed in the background
# instead, that sync landed on the next step's container start (run 45694133205, notes bats). So
# in a GitHub job a finished container is left running, and the runner pod's deletion discards it;
# bats has already cleaned its /tmp. A cancel removes it in the background (its output nowhere, so
# the step does not wait), which kills the command. Its entrypoint is sleep, so the passwd entry is
# written once, by the exec's test-entry. Anywhere else, CI set or not, it is the plain docker run.
run_in_image() {
  [ -n "${GITHUB_ACTIONS:-}" ] || exec "$DOCKER" run "${run_args[@]}" "$IMAGE" "$@"
  local rc=0
  cid=$("$DOCKER" run -d --entrypoint sleep "${run_args[@]}" "$IMAGE" infinity)
  trap '"$DOCKER" rm -f "$cid" </dev/null >/dev/null 2>&1 & exit 143' TERM INT
  "$DOCKER" exec "$cid" /usr/local/bin/test-entry "$@" &
  wait "$!" || rc=$?
  exit "$rc"
}

if [ "${1:-}" = "--run" ]; then
  shift
  # With no command, docker would run the image's CMD: the whole container suite.
  [ $# -gt 0 ] || { echo "docker.sh: --run needs a command" >&2; exit 2; }
  run_in_image "$@"
fi

targets=("${@:-test-container}")
run_in_image make -C tests "${targets[@]}"
