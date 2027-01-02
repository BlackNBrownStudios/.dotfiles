#!/usr/bin/env bats
# tests/docker.sh builds its image once: the tag ends in a hash of what the image is built
# from, and an image present under that tag is not built again (CI restores it from cache).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  T="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$T/tests/vendor/bats-core/bin" "$T/.local/src/tmux/patched" "$T/bin"
  cp "$BATS_TEST_DIRNAME/../docker.sh" "$BATS_TEST_DIRNAME/../cpus.sh" "$BATS_TEST_DIRNAME/../cargo-ci.env" "$BATS_TEST_DIRNAME/../rust.sh" "$T/tests/"
  echo 'FROM scratch' > "$T/tests/Dockerfile"
  echo 1.99.1 > "$T/tests/rust-toolchain"
  echo 'patch' > "$T/.local/src/tmux/patched/a.patch"
  printf '#!/bin/sh\n' > "$T/tests/vendor/bats-core/bin/bats"
  chmod +x "$T/tests/vendor/bats-core/bin/bats"
  LOG="$BATS_TEST_TMPDIR/docker.log"
  # A fake docker: logs each call; `image inspect` succeeds only when $PRESENT exists. A detached
  # run prints a container id, and an exec exits $EXEC_RC.
  cat > "$T/bin/docker" <<FAKE
#!/bin/sh
echo "\$*" >> "$LOG"
echo "\$CARGO_BUILD_JOBS/\$RUST_JOBS" >> "$LOG.jobs"
[ "\$1 \$2" = "image inspect" ] && { [ -e "$BATS_TEST_TMPDIR/present" ]; exit; }
[ "\$1 \$2" = "image ls" ] && { cat "$BATS_TEST_TMPDIR/images" 2>/dev/null; exit 0; }
[ "\$1 \$2" = "run -d" ] && { echo cid1; exit 0; }
[ "\$1" = exec ] && exit "\${EXEC_RC:-0}"
[ "\$1" = build ] && [ "\${FAIL_BUILD_502:-}" = 1 ] && [ ! -e "$BATS_TEST_TMPDIR/build-502" ] && {
  touch "$BATS_TEST_TMPDIR/build-502"
  echo 'failed to solve: koalaman/shellcheck: manifest HEAD https://docker.io: 502 Bad Gateway' >&2
  exit 1
}
[ "\$1" = build ] && [ "\${FAIL_BUILD:-}" = 502 ] && { echo 'unexpected status from HEAD request: 502 Bad Gateway' >&2; exit 17; }
[ "\$1" = build ] && [ "\${FAIL_BUILD:-}" = 1 ] && { echo 'failed to solve: process "/bin/sh -c apt-get install" did not complete' >&2; exit 17; }
exit 0
FAKE
  chmod +x "$T/bin/docker"
  export DOCKER="$T/bin/docker"
  # The copy plays a host's docker.sh, so not the in-image one a job-pod job runs (ar-6016).
  # A host that is itself cgroup-limited must not shape the count tests/cpus.sh gives.
  export CGROUP_CPU_MAX="$BATS_TEST_TMPDIR/no-cpu-max"
  unset CI CI_CPU_MILLI CARGO_BUILD_JOBS RUST_JOBS CARGO_INCREMENTAL CARGO_PROFILE_DEV_DEBUG COCKPIT_TEST_IMAGE TEST_IMAGE_KIND TMUX_REF TMUX_STOCK FZF_REF COCKPIT_TEST_DISPOSABLE GITHUB_ACTIONS
}

@test "the tag changes when the Dockerfile, the context or a build arg changes" {
  run "$T/tests/docker.sh" --image
  assert_success
  base="$output"
  [[ "$base" =~ ^cockpit-tests:tmux3\.8-fzf[0-9.]+-[0-9a-f]{12}$ ]]
  run "$T/tests/docker.sh" --image
  assert_output "$base"
  echo 'RUN true' >> "$T/tests/Dockerfile"
  run "$T/tests/docker.sh" --image
  refute_output "$base"
  df="$output"
  echo more >> "$T/.local/src/tmux/patched/a.patch"
  run "$T/tests/docker.sh" --image
  refute_output "$df"
  ctx="$output"
  TMUX_REF=3.4 run "$T/tests/docker.sh" --image
  refute_output "$ctx"
}

@test "--build builds a missing image and exits without running the suite" {
  run "$T/tests/docker.sh" --build
  assert_success
  run grep -c '^build ' "$LOG"
  assert_output 1
  run grep -c '^run ' "$LOG"
  assert_output 0
}

@test "a hosted shard retries its image build after a transient shellcheck 502" {
  FAIL_BUILD_502=1 BUILD_RETRY_DELAY=0 run "$T/tests/docker.sh" --build
  assert_success
  assert_output --partial 'koalaman/shellcheck: manifest HEAD https://docker.io: 502 Bad Gateway'
  assert_output --partial 'image build attempt 1 of 3 hit a registry fault (rc 1); retrying'
  run grep -c '^build ' "$LOG"
  assert_output 2
  run grep -c '^run ' "$LOG"
  assert_output 0
}

@test "a registry fault on every try fails with docker's rc after 3 tries" {
  FAIL_BUILD=502 BUILD_RETRY_DELAY=0 run "$T/tests/docker.sh" --build
  assert_failure 17
  assert_output --partial 'image build attempt 2 of 3 hit a registry fault (rc 17); retrying'
  refute_output --partial 'attempt 3 of 3'
  run grep -c '^build ' "$LOG"
  assert_output 3
}

@test "a build error that is no registry fault fails on its first try, never retried" {
  FAIL_BUILD=1 BUILD_RETRY_DELAY=0 run "$T/tests/docker.sh" --build
  assert_failure 17
  assert_output --partial 'did not complete'
  refute_output --partial 'retrying'
  run grep -c '^build ' "$LOG"
  assert_output 1
}

@test "an image present under its tag is not built again" {
  touch "$BATS_TEST_TMPDIR/present"
  run "$T/tests/docker.sh" --build
  assert_success
  assert_output --partial 'present, not rebuilt'
  run grep -c '^build ' "$LOG"
  assert_output 0
}

@test "TEST_IMAGE_BASE takes a stage from a built image, and a plain build names none" {
  TEST_IMAGE_KIND=rust TEST_IMAGE_BASE=editors=docker-image://reg:5000/i:t run "$T/tests/docker.sh" --build
  assert_success
  run grep -c '^build .*--build-context editors=docker-image://reg:5000/i:t .*--target rust ' "$LOG"
  assert_output 1
  : > "$LOG"
  TEST_IMAGE_KIND=rust run "$T/tests/docker.sh" --build
  assert_success
  run grep -c '^build .*--build-context' "$LOG"
  assert_output 0
}

@test "an image named by COCKPIT_TEST_IMAGE is always built" {
  touch "$BATS_TEST_TMPDIR/present"
  COCKPIT_TEST_IMAGE=mine:latest run "$T/tests/docker.sh" --build
  assert_success
  run grep -c '^build .*-t mine:latest' "$LOG"
  assert_output 1
}

@test "a new build drops the same tmux/fzf pair's older images, and nothing else" {
  run "$T/tests/docker.sh" --image
  new="$output"
  printf '%s\n' "${new%-*}-0123456789ab" "$new" "cockpit-tests:tmux3.4-fzf0.74.1-0123456789ab" \
    > "$BATS_TEST_TMPDIR/images"
  run "$T/tests/docker.sh" --build
  assert_success
  run grep '^rmi' "$LOG"
  assert_output "rmi ${new%-*}-0123456789ab"
}

@test "each kind has its own tag, the full one keeps the old shape, and --build targets the kind" {
  run "$T/tests/docker.sh" --image
  full="$output"
  [[ "$full" =~ ^cockpit-tests:tmux3\.8- ]]
  TEST_IMAGE_KIND=full run "$T/tests/docker.sh" --image
  assert_output "$full"
  for kind in lean editors rust browser; do
    TEST_IMAGE_KIND=$kind run "$T/tests/docker.sh" --image
    [[ "$output" =~ ^cockpit-tests:$kind-[0-9a-f]{12}$ ]] || fail "$output"
  done
  TEST_IMAGE_KIND=lean run "$T/tests/docker.sh" --build
  assert_success
  run grep -c '^build .*--target lean ' "$LOG"
  assert_output 1
  run "$T/tests/docker.sh" --build
  run grep -c '^build .*--target full ' "$LOG"
  assert_output 1
}

@test "only the full image's tag depends on tmux and fzf, so each tmux of the drift sweep builds on the one browser stage (ar-10108)" {
  for kind in lean editors rust browser; do
    TEST_IMAGE_KIND=$kind run "$T/tests/docker.sh" --image
    tag="$output"
    TMUX_REF=3.4 TMUX_STOCK=1 FZF_REF=0.1 TEST_IMAGE_KIND=$kind run "$T/tests/docker.sh" --image
    assert_output "$tag"
  done
  # True only while no earlier stage takes one of them: an ARG above its stage would leave a stale image under that tag.
  run sed '/^FROM browser AS full$/,$d' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_line 'FROM rust AS browser'
  assert_line 'ARG PLAYWRIGHT_CORE'
  refute_line --regexp '^[^#]*(TMUX_REF|TMUX_STOCK|FZF_REF)'
  run sed '/^FROM rust AS browser$/,$d' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_line 'FROM editors AS rust'
  refute_line --regexp '^[^#]*PLAYWRIGHT_CORE'
  run sed '/^FROM editors AS rust$/,$d' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_line 'FROM lean AS editors'
  refute_line --regexp '^[^#]*RUST_TOOLCHAIN'
}

# tags: every kind's tag, one a line, smallest stage first
tags() { for kind in lean editors rust browser full; do TEST_IMAGE_KIND=$kind "$T/tests/docker.sh" --image; done; }

@test "a playwright or rust bump makes a new tag for the stages that hold it, and no other" {
  tags >"$BATS_TEST_TMPDIR/before"
  sed -i 's/^PLAYWRIGHT_CORE=.*/PLAYWRIGHT_CORE=0.0.1/' "$T/tests/docker.sh"
  tags >"$BATS_TEST_TMPDIR/playwright"
  run grep -vxFf "$BATS_TEST_TMPDIR/before" "$BATS_TEST_TMPDIR/playwright"
  assert_line --index 0 --regexp '^cockpit-tests:browser-'
  assert_line --index 1 --regexp '^cockpit-tests:tmux'
  [ "${#lines[@]}" -eq 2 ] || fail "$output"
  echo 1.99.0 > "$T/tests/rust-toolchain"
  tags >"$BATS_TEST_TMPDIR/rust"
  run grep -vxFf "$BATS_TEST_TMPDIR/playwright" "$BATS_TEST_TMPDIR/rust"
  assert_line --index 0 --regexp '^cockpit-tests:rust-'
  assert_line --index 1 --regexp '^cockpit-tests:browser-'
  assert_line --index 2 --regexp '^cockpit-tests:tmux'
  [ "${#lines[@]}" -eq 3 ] || fail "$output"
}

@test "a kind that is not a Dockerfile stage is refused" {
  TEST_IMAGE_KIND=slim run "$T/tests/docker.sh" --image
  assert_failure 2
  assert_output --partial 'lean, editors, rust, browser or full'
}

@test "a new build of one kind leaves the other kinds' images alone" {
  TEST_IMAGE_KIND=lean run "$T/tests/docker.sh" --image
  lean="$output"
  run "$T/tests/docker.sh" --image
  full="$output"
  printf '%s\n' "${lean%-*}-0123456789ab" "${full%-*}-0123456789ab" "$full" > "$BATS_TEST_TMPDIR/images"
  TEST_IMAGE_KIND=lean run "$T/tests/docker.sh" --build
  assert_success
  run grep '^rmi' "$LOG"
  assert_output "rmi ${lean%-*}-0123456789ab"
}

@test "tests/Dockerfile defines every stage docker.sh can target" {
  for kind in lean editors rust browser full; do
    grep -qE "^FROM .* AS $kind\$" "$BATS_TEST_DIRNAME/../Dockerfile" || fail "no stage named $kind in tests/Dockerfile"
  done
}

# flushing <Dockerfile>: each instruction line that installs packages with dpkg's fsyncs on
flushing() {
  grep -nE '^[^#]*(apt(-get)? [^|&;]*install|dpkg (-i|--install)|--with-deps)' "$1" | grep -vE 'eatmydata (apt-get install|node )|install -y --no-install-recommends eatmydata \\$'
}

@test "every package install in tests/Dockerfile skips fsync, so a busy disk cannot run the image job out of time (ar-10108)" {
  run flushing "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_failure 1
  assert_output ''
  # Negative control: each install without eatmydata is named.
  sed 's/eatmydata apt-get/apt-get/; s/eatmydata node/node/' "$BATS_TEST_DIRNAME/../Dockerfile" >"$BATS_TEST_TMPDIR/flushes"
  run flushing "$BATS_TEST_TMPDIR/flushes"
  assert_success
  [ "${#lines[@]}" -eq 4 ] || fail "$output"
}

@test "tests/Dockerfile fetches GNU sources through the mirror redirector, never ftp.gnu.org alone" {
  run grep -nE '^[^#]*https?://ftp\.gnu\.org' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_failure 1
  grep -q 'https://ftpmirror\.gnu\.org/bash/' "$BATS_TEST_DIRNAME/../Dockerfile" || fail "the bash stage no longer fetches from ftpmirror.gnu.org"
}

@test "the shard's tree time reaches the container by name" {
  touch "$BATS_TEST_TMPDIR/present"
  SHARD_TREE_AT=1 run "$T/tests/docker.sh" --run x
  assert_success
  run grep -cE '^run .*--env SHARD_TREE_AT ' "$LOG"
  assert_output 1
}

# In a GitHub job the command runs by docker exec in a detached container, so the step never
# waits on the container's exit and removal (ar-5740); anywhere else, CI set or not, it is one docker run.
@test "in a GitHub job a command runs by docker exec in a detached container and keeps its exit status" {
  touch "$BATS_TEST_TMPDIR/present"
  GITHUB_ACTIONS=true EXEC_RC=3 run "$T/tests/docker.sh" --run x y
  assert_failure 3
  run grep -E '^run -d --entrypoint sleep .* infinity$' "$LOG"
  assert_success
  run grep -cxF 'exec cid1 /usr/local/bin/test-entry x y' "$LOG"
  assert_output 1
  run grep -c '^rm ' "$LOG"
  assert_output 0
}

@test "outside a GitHub job a command is one docker run, with no exec, even with CI set" {
  touch "$BATS_TEST_TMPDIR/present"
  CI=true run "$T/tests/docker.sh" --run x y
  assert_success
  run grep -cE '^run .* x y$' "$LOG"
  assert_output 1
  run grep -cE '^(exec|run -d) ' "$LOG"
  assert_output 0
}

# A runner pod books 370m and sees the host's cores, so cargo's own default ran nproc rustc in it (ar-8475).
@test "on CI the crate gate's job counts come from tests/cpus.sh and pass into the container" {
  touch "$BATS_TEST_TMPDIR/present"
  printf '#!/bin/sh\necho 32\n' >"$T/bin/nproc"
  chmod +x "$T/bin/nproc"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=370 run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -cE '^run .*--env RUST_JOBS .*--env CARGO_BUILD_JOBS|^run .*--env CARGO_BUILD_JOBS .*--env RUST_JOBS' "$LOG"
  assert_output 1
  run grep -vxF '1/1' "$LOG.jobs"
  assert_failure
}

# The rust job's runner has 4 cores: every crate's run gates 4 at once with 1
# rustc each, a pick of fewer units gives each its share, and a 1-CPU pod gates one (ar-9048). Two
# members of one workspace are one unit: they share its target/ (tests/rust.sh --units, ar-10965).
@test "on CI the crate gate runs as many units at once as the pod books CPUs, at most the picked ones" {
  touch "$BATS_TEST_TMPDIR/present"
  printf '#!/bin/sh\necho 32\n' >"$T/bin/nproc"
  chmod +x "$T/bin/nproc"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=4000 run "$T/tests/docker.sh" test-rust
  assert_success
  run sort -u "$LOG.jobs"
  assert_output '1/4'
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=4000 run "$T/tests/docker.sh" test-rust 'CRATES=.local/src/a .local/src/b '  # tests.yml's tr leaves a trailing space
  assert_success
  run sort -u "$LOG.jobs"
  assert_output '2/2'
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=4000 run "$T/tests/docker.sh" test-rust 'CRATES=.local/src/a'
  assert_success
  run sort -u "$LOG.jobs"
  assert_output '4/1'
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=1000 run "$T/tests/docker.sh" test-rust
  assert_success
  run sort -u "$LOG.jobs"
  assert_output '1/1'
  rm -f "$LOG.jobs"
  printf '[workspace]\nmembers = ["a", "b"]\n' >"$T/.local/src/Cargo.toml"
  PATH="$T/bin:$PATH" CI=true CI_CPU_MILLI=4000 run "$T/tests/docker.sh" test-rust 'CRATES=.local/src/a .local/src/b '
  assert_success
  run sort -u "$LOG.jobs"
  assert_output '4/1'
}

@test "on CI a caller's positive counts stay, a zero, a leading zero or a word is replaced, and off CI neither is set" {
  touch "$BATS_TEST_TMPDIR/present"
  printf '#!/bin/sh\necho 4\n' >"$T/bin/nproc"
  chmod +x "$T/bin/nproc"
  CI=true CARGO_BUILD_JOBS=3 RUST_JOBS=2 run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -vxF '3/2' "$LOG.jobs"
  assert_failure
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true CARGO_BUILD_JOBS=08 RUST_JOBS=x run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -vxF '1/4' "$LOG.jobs"
  assert_failure
  rm -f "$LOG.jobs"
  run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -vxF '/' "$LOG.jobs"
  assert_failure
  [ -s "$LOG.jobs" ]
}

@test "on CI a --run is one cargo with all the CPUs and no RUST_JOBS, so a bats target run through it sees the gate's default" {
  touch "$BATS_TEST_TMPDIR/present"
  printf '#!/bin/sh\necho 4\n' >"$T/bin/nproc"
  chmod +x "$T/bin/nproc"
  PATH="$T/bin:$PATH" CI=true run "$T/tests/docker.sh" --run x y
  assert_success
  run grep -vxF '4/' "$LOG.jobs"
  assert_failure
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true CARGO_BUILD_JOBS=0 RUST_JOBS=3 run "$T/tests/docker.sh" --run x y
  assert_success
  run grep -vxF '4/3' "$LOG.jobs"
  assert_failure
}

@test "on CI the crate gate splits the CPUs between crates and rustc" {
  touch "$BATS_TEST_TMPDIR/present"
  printf '#!/bin/sh\necho 4\n' >"$T/bin/nproc"
  chmod +x "$T/bin/nproc"
  PATH="$T/bin:$PATH" CI=true run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -vxF '1/4' "$LOG.jobs"
  assert_failure
  rm -f "$LOG.jobs"
  PATH="$T/bin:$PATH" CI=true RUST_JOBS=2 run "$T/tests/docker.sh" test-rust
  assert_success
  run grep -vxF '2/2' "$LOG.jobs"
  assert_failure
}

@test "on CI a bats target gets neither job count, so the rust gate's own tests see its defaults" {
  touch "$BATS_TEST_TMPDIR/present"
  CI=true CI_CPU_MILLI=370 run "$T/tests/docker.sh" test-files
  assert_success
  run grep -vxF '/' "$LOG.jobs"
  assert_failure
}

# Rust pods sharing a node wrote every test binary's debuginfo to one saturated disk (ar-10636), and
# the cargo cache key hashes tests/cargo-ci.env, so every CI cargo run must take exactly its settings.
@test "on CI every docker run takes tests/cargo-ci.env's settings, and off CI none" {
  touch "$BATS_TEST_TMPDIR/present"
  printf 'X_ONE=1\nX_TWO=two\n' >"$T/tests/cargo-ci.env"
  sed -i 's/echo "\$CARGO_BUILD_JOBS\/\$RUST_JOBS"/echo "$X_ONE\/$X_TWO"/' "$T/bin/docker"
  CI=true run "$T/tests/docker.sh" --run x y
  assert_success
  run grep -cE '^run .*--env X_ONE --env X_TWO ' "$LOG"
  assert_output 1
  run sort -u "$LOG.jobs"
  assert_output '1/two'
  rm -f "$LOG" "$LOG.jobs"
  run "$T/tests/docker.sh" --run x y
  assert_success
  run grep -c -- '--env X_' "$LOG"
  assert_output 0
  run sort -u "$LOG.jobs"
  assert_output '/'
}

@test "the repo's tests/cargo-ci.env turns off CI debuginfo, incremental state and the fronts' optimization" {
  run grep -cxE 'CARGO_PROFILE_DEV_DEBUG=0|CARGO_INCREMENTAL=0|CARGO_PROFILE_RELEASE_OPT_LEVEL=0' "$BATS_TEST_DIRNAME/../cargo-ci.env"
  assert_output 3
}
