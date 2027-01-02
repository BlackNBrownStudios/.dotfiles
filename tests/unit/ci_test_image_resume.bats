#!/usr/bin/env bats
# The test-image action's build step (ar-13097): a stage is built on the registry's copy of the stage
# before it, so a rerun of the image job continues where an earlier attempt stopped.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
}

# run_build <kind> <manifest exit> [login]: the action's build step against a stub docker and docker.sh; prints the base it builds on
run_build() {
  local d="$BATS_TEST_TMPDIR/build"
  mkdir -p "$d/bin" "$d/tests"
  printf '%s\n' '#!/bin/bash' '[ "$1" != manifest ] || exit "$STUB_RC"' >"$d/bin/docker"
  printf '%s\n' '#!/bin/bash' 'case "$1" in --image) echo "cockpit-tests:$TEST_IMAGE_KIND-t1" ;; --build) echo "base=${TEST_IMAGE_BASE:-none}" ;; esac' >"$d/tests/docker.sh"
  chmod +x "$d/bin/docker" "$d/tests/docker.sh"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
print([s for s in steps if s.get("id") == "build"][0]["run"])' "$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml" >"$d/build.sh"
  (cd "$d" && PATH="$d/bin:$PATH" STUB_RC="$2" LOGIN="${3-true}" TEST_IMAGE_KIND="$1" TAG=cockpit-tests:x WEEK=2026-W48 \
    REGISTRY=registry.invalid:5000 bash -e -o pipefail build.sh)
}

@test "a stage is built on the registry's copy of the stage before it, so a rerun keeps an earlier attempt's stages (ar-13097)" {
  local repo=registry.invalid:5000/kblab-ci/dotfiles/test-image
  run run_build rust 0
  assert_success
  assert_line "base=editors=docker-image://$repo:editors-t1-2026-W48"
  run run_build browser 0
  assert_line "base=rust=docker-image://$repo:rust-t1-2026-W48"
  run run_build full 0
  assert_line "base=browser=docker-image://$repo:browser-t1-2026-W48"
  # The first stage has none before it; a stage the registry lacks, or no registry, is a whole build.
  run run_build editors 0
  assert_output 'base=none'
  run run_build rust 1
  assert_success
  assert_output 'base=none'
  run run_build rust 0 ''
  assert_output 'base=none'
}
