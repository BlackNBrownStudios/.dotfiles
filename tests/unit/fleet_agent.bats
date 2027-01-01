#!/usr/bin/env bats
# fleet-agent, the one launcher of the fleet-agent image: what `up` hands docker (the port sshd
# answers on, the volumes that hold every login, only the authorized_keys file, a cpuset so nproc
# inside is honest), that it reuses a container only when nothing it was started with changed, that
# `down` never removes a volume, and that the CI smoke still finds probe_hosts' readiness probe in
# the fleet crate, so a reworded probe fails here and not only in the image job. Also which paths run the image
# job (.github/workflows/fleet-agent.yml).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  FLEET_AGENT="$REPO_ROOT/.local/bin/fleet-agent"
  export DOCKER_LOG="$SANDBOX/docker.log"
  export FLEET_AGENT_KEYS="$SANDBOX/authorized_keys"
  echo 'ssh-ed25519 AAAA test' >"$FLEET_AGENT_KEYS"
  # docker: log each call. `inspect` answers with $DOCKER_SPEC as the container's spec label, and
  # fails when it is unset (no container yet); `image inspect` prints one fixed image id.
  cat >"$SANDBOX/bin/docker" <<'STUB'
#!/bin/sh
echo "$*" >>"$DOCKER_LOG"
case "$1 $2" in
  "inspect "*) [ -n "${DOCKER_SPEC:-}" ] || exit 1; echo "$DOCKER_SPEC" ;;
  "image inspect") echo sha256:img ;;
esac
exit 0
STUB
  chmod +x "$SANDBOX/bin/docker"
  printf '#!/bin/sh\necho 8\n' >"$SANDBOX/bin/nproc" && chmod +x "$SANDBOX/bin/nproc"
  export FLEET_AGENT_MEM=4g
}

@test "up starts the image under systemd with the home and host-key volumes, the keys file and a cpuset" {
  run "$FLEET_AGENT" up
  assert_success
  assert_output --partial 'started ghcr.io/kblack0610/fleet-agent:latest on port 2223 (6 cores, 4g)'
  run grep '^run ' "$DOCKER_LOG"
  assert_output --partial '-p 2223:22'
  assert_output --partial '--restart unless-stopped'
  assert_output --partial '--cpuset-cpus 0-5'
  assert_output --partial '-v fleet-agent-home:/home/kblack0610'
  assert_output --partial '-v fleet-agent-hostkeys:/etc/ssh/keys'
  assert_output --partial "-v $FLEET_AGENT_KEYS:/etc/fleet-agent/authorized_keys:ro"
  # systemd as PID 1 needs the host's cgroup tree and a tmpfs /run.
  assert_output --partial '--cgroupns host -v /sys/fs/cgroup:/sys/fs/cgroup:rw'
  assert_output --partial '--tmpfs /run --tmpfs /run/lock'
  assert_output --partial "--label fleet-agent.spec=sha256:img 2223 6 4g $FLEET_AGENT_KEYS"
  refute_output --partial '/.ssh:'
}

@test "the image job names the image in the repo owner's ghcr namespace, the one its token can push to" {
  step=$(sed -n 's/^ *run: \(echo "IMAGE=.*\)$/\1/p' "$REPO_ROOT/.github/workflows/fleet-agent.yml")
  [ -n "$step" ]
  GITHUB_ENV="$SANDBOX/env" GITHUB_REPOSITORY_OWNER=SomeOrg bash -c "$step"
  run cat "$SANDBOX/env"
  assert_output 'IMAGE=ghcr.io/someorg/fleet-agent'
  run grep -c 'IMAGE: ghcr.io/' "$REPO_ROOT/.github/workflows/fleet-agent.yml"
  assert_output 0
}

@test "up reuses a container started from the same image with the same settings" {
  DOCKER_SPEC="sha256:img 2223 6 4g $FLEET_AGENT_KEYS" run "$FLEET_AGENT" up
  assert_success
  assert_output --partial 'fleet-agent: up ('
  run cat "$DOCKER_LOG"
  assert_output --partial 'start fleet-agent'
  refute_output --partial 'run -d'
}

@test "up replaces a container whose settings changed, and says its sessions end" {
  DOCKER_SPEC="sha256:img 2223 6 4g $FLEET_AGENT_KEYS" FLEET_AGENT_PORT=2224 run "$FLEET_AGENT" up
  assert_success
  assert_output --partial 'replacing fleet-agent ends its tmux sessions'
  run grep '^run ' "$DOCKER_LOG"
  assert_output --partial '-p 2224:22'
}

@test "up refuses more cores than the box has" {
  FLEET_AGENT_CPUS=9 run "$FLEET_AGENT" up
  assert_failure 2
  assert_output --partial 'FLEET_AGENT_CPUS=9, this box has 8'
  [ ! -e "$DOCKER_LOG" ]
}

@test "up refuses with no authorized_keys, since no one could log in" {
  FLEET_AGENT_KEYS="$SANDBOX/none" run "$FLEET_AGENT" up
  assert_failure 2
  assert_output --partial 'missing or empty'
  [ ! -e "$DOCKER_LOG" ]
}

@test "down removes the container and never a volume" {
  run "$FLEET_AGENT" down
  assert_success
  assert_output --partial 'volumes kept'
  run cat "$DOCKER_LOG"
  assert_output 'rm -f fleet-agent'
}

@test "an unknown verb prints usage and exits 2" {
  run "$FLEET_AGENT" sideways
  assert_failure 2
  assert_output --partial 'usage: fleet-agent up|down|status|shell'
}

@test "the smoke reads probe_hosts' readiness probe out of the fleet crate" {
  run "$REPO_ROOT/tests/fleet-agent-smoke.sh" --probe
  assert_success
  assert_output --partial 'test -f "$st/.sync/peer" && echo 1 || echo 0'
  assert_output --partial 'echo kit; [ "$0" = kept ] || fleet-dispatch kit'   # the smoke runs it as _, the full probe
  refute_output --partial "'\\''"
}

@test "the smoke holds the image to every front .local/bin links and every tool the installer builds, from their own lists (ar-10938)" {
  local want tools t
  want=$(find "$REPO_ROOT/.local/bin/" -maxdepth 1 -type l -lname '../src/target/release/*' -printf '%f\n')
  [ -n "$want" ] || fail "no front read from .local/bin"
  tools=$(bash -c '. "$1" && local_rust_tools' _ "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh" | cut -d: -f1)
  [ -n "$tools" ] || fail "no Rust tool read from the installer"
  run "$REPO_ROOT/tests/fleet-agent-smoke.sh" --tools
  assert_success
  for t in $want $tools; do assert_line "$t"; done
  # A front named in the smoke's own tool check is a copy: adding one would run the image job on its PR again.
  sed -n '/^on_node sh -c .set -e$/,$p' "$REPO_ROOT/tests/fleet-agent-smoke.sh" >"$SANDBOX/check"
  [ -s "$SANDBOX/check" ] || fail "no tool check read from the smoke"
  run grep -nwE "$(paste -sd'|' <<<"$want")" "$SANDBOX/check"
  assert_failure 1
}

@test "the smoke fails when any tool's version call fails, not only the last one's, or a Rust tool is missing (ar-10938)" {
  local t bad
  { echo 'set -euo pipefail; on_node() { "$@"; }; rust_tools="smoke-rust-tool " fronts=front'
    sed -n '/^on_node sh -c .set -e$/,$p' "$REPO_ROOT/tests/fleet-agent-smoke.sh"; } >"$SANDBOX/check"
  mkdir -p "$SANDBOX/tools"
  for t in claude tmux codex opencode pnpm uv kubectl wt smoke-rust-tool front; do
    printf '%s\n' '#!/bin/sh' '[ "${0##*/}" != "$BAD_TOOL" ]' >"$SANDBOX/tools/$t"
  done
  chmod +x "$SANDBOX/tools/"*
  BAD_TOOL='' PATH="$SANDBOX/tools:$PATH" run bash "$SANDBOX/check"
  assert_success
  assert_output --partial 'smoke: ok'
  for bad in claude tmux pnpm uv kubectl front; do
    BAD_TOOL=$bad PATH="$SANDBOX/tools:$PATH" run bash "$SANDBOX/check"
    assert_failure
    refute_output --partial 'smoke: ok'
  done
  rm "$SANDBOX/tools/smoke-rust-tool"
  BAD_TOOL='' PATH="$SANDBOX/tools:$PATH" run bash "$SANDBOX/check"
  assert_failure
  assert_output --partial 'smoke: smoke-rust-tool is not on PATH in the image'
}

# push_plan <outcome>... -- a docker stub whose Nth push answers the Nth outcome: ok, 503 (ghcr's
# blob upload answer in run 48602282987), closed (the dropped upload in run 49039819659), pipe, blob
# (the manifest ghcr refused in run 52905677782), unknownblob (the stage push ghcr refused in run
# 52995411775) or denied.
push_plan() {
  export PUSH_PLAN="$SANDBOX/push.plan"
  printf '%s\n' "$@" >"$PUSH_PLAN"
  cat >"$SANDBOX/bin/docker" <<'STUB'
#!/bin/sh
echo "$*" >>"$DOCKER_LOG"
[ "$1" = push ] || exit 0
n=$(grep -c '^push ' "$DOCKER_LOG")
case $(sed -n "${n}p" "$PUSH_PLAN") in
  ok) echo pushed; exit 0 ;;
  503) echo 'unknown: failed to copy: unexpected status from PUT request to https://ghcr.io/v2/o/fleet-agent/blobs/upload/1: 503 '; exit 1 ;;
  closed) echo 'failed to copy: failed to do request: Put "https://ghcr.io/v2/o/fleet-agent/blobs/upload/1": write tcp 10.0.0.1:47664->172.0.0.1:443: use of closed network connection'; exit 1 ;;
  pipe) echo 'failed to copy: failed to do request: Put "https://ghcr.io/v2/o/fleet-agent/blobs/upload/1": write tcp 10.0.0.1:47664->172.0.0.1:443: write: broken pipe'; exit 1 ;;
  blob) printf 'errors:\nmanifest blob unknown: blob unknown to registry\n'; exit 1 ;;
  unknownblob) printf '3bacc473211b: Preparing\nunknown blob\n'; exit 1 ;;
  *) echo 'denied: installation does not exist'; exit 1 ;;
esac
STUB
  chmod +x "$SANDBOX/bin/docker"
}

@test "the image job's push sends the stages built here, then the sha tag, then latest, and retries a registry 503 (ar-8852, ar-10569)" {
  push_plan ok 503 ok ok
  printf 'img-base:k1\n' >"$SANDBOX/built"
  cd "$REPO_ROOT"
  IMAGE=img GITHUB_SHA=abc FLEET_AGENT_BUILT="$SANDBOX/built" PUSH_RETRY_DELAY=0 run containers/fleet-agent/build.sh push
  assert_success
  assert_output --partial '::warning::push of img:abc hit a transient registry error on attempt 1 of 3'
  run grep '^push ' "$DOCKER_LOG"
  assert_output $'push img-base:k1\npush img:abc\npush img:abc\npush img:latest'
  grep -q 'build.sh push' "$REPO_ROOT/.github/workflows/fleet-agent.yml"
}

# push_retries <outcome> -- the first push of the sha tag fails with <outcome>; push.sh retries it.
push_retries() {
  push_plan "$1" ok ok
  PUSH_RETRY_DELAY=0 run "$REPO_ROOT/containers/fleet-agent/push.sh" img:abc img:latest
  assert_success
  assert_output --partial '::warning::push of img:abc hit a transient registry error on attempt 1 of 3'
  run grep '^push ' "$DOCKER_LOG"
  assert_output $'push img:abc\npush img:abc\npush img:latest'
}

@test "the image push retries an upload ghcr dropped: use of closed network connection (ar-9378)" {
  push_retries closed
}

@test "the image push retries an upload ghcr dropped: broken pipe (ar-9378)" {
  push_retries pipe
}

@test "the image push retries a manifest ghcr refused with blob unknown (ar-12711)" {
  push_retries blob
}

@test "the image push retries a stage push ghcr refused with unknown blob (ar-12904)" {
  push_retries unknownblob
}

@test "the image push fails at once on a denied push and never moves latest" {
  push_plan denied ok
  PUSH_RETRY_DELAY=0 run "$REPO_ROOT/containers/fleet-agent/push.sh" img:abc img:latest
  assert_failure 1
  assert_output --partial '::error::push of img:abc failed on attempt 1 of 3'
  run cat "$DOCKER_LOG"
  assert_output 'push img:abc'
}

@test "the image push stops after its last attempt at a registry that keeps failing" {
  push_plan 503 503 503 ok
  PUSH_RETRY_DELAY=0 run "$REPO_ROOT/containers/fleet-agent/push.sh" img:abc img:latest
  assert_failure 1
  assert_output --partial '::error::push of img:abc failed on attempt 3 of 3'
  run grep -c '^push img:abc$' "$DOCKER_LOG"
  assert_output 3
  refute grep -q latest "$DOCKER_LOG"
}

# build_plan <pullable stage>... -- a docker stub: `pull` and `manifest inspect` succeed for a ref ending in
# -<stage>:<key> named here and fail for any other; every call is logged.
build_plan() {
  export PULLABLE="$*"
  cat >"$SANDBOX/bin/docker" <<'STUB'
#!/bin/sh
echo "$*" >>"$DOCKER_LOG"
[ "$1" = pull ] || [ "$1" = manifest ] || exit 0
for s in $PULLABLE; do case "$3" in *-"$s":*) exit 0 ;; esac; done
exit 1
STUB
  chmod +x "$SANDBOX/bin/docker"
  export IMAGE=img GITHUB_SHA=abc FLEET_AGENT_BUILT="$SANDBOX/built"
}

@test "build.sh pulls the stage images for their keys and builds only the final image (ar-10569)" {
  build_plan base tools
  run "$REPO_ROOT/containers/fleet-agent/build.sh" build
  assert_success
  run grep -c '^build ' "$DOCKER_LOG"
  assert_output 1
  run grep '^build ' "$DOCKER_LOG"
  assert_output --regexp 'build-arg FLEET_REV=abc --build-arg BASE_IMAGE=img-base:[0-9a-f]{16} --build-arg TOOLS_IMAGE=img-tools:[0-9a-f]{16} -t img:abc -t img:latest '
  [ ! -s "$SANDBOX/built" ]
  # a pulled base needs no os: it is not even asked for
  refute grep -q 'img-os' "$DOCKER_LOG"
}

@test "build.sh builds a base whose key has no image on the os image it pulls, so an installer edit reinstalls no apt package (ar-11878)" {
  build_plan os tools
  run "$REPO_ROOT/containers/fleet-agent/build.sh" build
  assert_success
  assert_line --regexp '^build: os pulled from img-os:[0-9a-f]{16}$'
  run grep '^build ' "$DOCKER_LOG"
  assert_line --index 0 --regexp -- '--target base --build-arg OS_IMAGE=img-os:[0-9a-f]{16} -t img-base:[0-9a-f]{16} '
  run grep -c -- '--target os' "$DOCKER_LOG"
  assert_output 0
}

@test "build.sh builds a stage whose key has no image, tools on the base it just built, and lists it for the push (ar-10569)" {
  build_plan
  run "$REPO_ROOT/containers/fleet-agent/build.sh" build
  assert_success
  run grep '^build ' "$DOCKER_LOG"
  assert_line --index 0 --regexp -- '--target os -t img-os:[0-9a-f]{16} '
  assert_line --index 1 --regexp -- '--target base --build-arg OS_IMAGE=img-os:[0-9a-f]{16} -t img-base:[0-9a-f]{16} '
  assert_line --index 2 --regexp -- '--target tools --build-arg BASE_IMAGE=img-base:[0-9a-f]{16} -t img-tools:[0-9a-f]{16} '
  assert_line --index 3 --regexp -- '-t img:abc -t img:latest '
  run sed 's/:.*//' "$SANDBOX/built"
  assert_output $'img-os\nimg-base\nimg-tools'
}

@test "a main push pushes each stage as soon as it is built, before the final image, and lists none for the later push (ar-10569)" {
  build_plan
  FLEET_AGENT_PUSH_STAGES=1 PUSH_RETRY_DELAY=0 run "$REPO_ROOT/containers/fleet-agent/build.sh" build
  assert_success
  run grep -E '^(push|build) ' "$DOCKER_LOG"
  assert_line --index 0 --regexp -- '^build .*--target os '
  assert_line --index 1 --regexp -- '^push img-os:[0-9a-f]{16}$'
  assert_line --index 2 --regexp -- '^build .*--target base '
  assert_line --index 3 --regexp -- '^push img-base:[0-9a-f]{16}$'
  assert_line --index 4 --regexp -- '^build .*--target tools '
  assert_line --index 5 --regexp -- '^push img-tools:[0-9a-f]{16}$'
  assert_line --index 6 --regexp -- '^build .* -t img:abc -t img:latest '
  [ ! -s "$SANDBOX/built" ]
}

@test "the daily run builds os and base fresh even where the registry has their keys, and still pulls the tools (ar-10569, ar-11878)" {
  build_plan os base tools
  FLEET_AGENT_REFRESH=1 run "$REPO_ROOT/containers/fleet-agent/build.sh" build
  assert_success
  run grep -c -- '--target os' "$DOCKER_LOG"
  assert_output 1
  run grep -c -- '--target base' "$DOCKER_LOG"
  assert_output 1
  run grep -c -- '--target tools' "$DOCKER_LOG"
  assert_output 0
}

@test "build.sh plan lists no stage when both images are in the registry, and pulls neither (ar-11876)" {
  build_plan base tools
  run "$REPO_ROOT/containers/fleet-agent/build.sh" plan
  assert_success
  assert_output ''
  run grep -c '^manifest inspect img-' "$DOCKER_LOG"
  assert_output 2
  refute grep -qE '^(pull|build) ' "$DOCKER_LOG"
}

@test "build.sh plan lists each stage whose key has no image, which the workflow then builds hosted (ar-11876)" {
  build_plan base
  run "$REPO_ROOT/containers/fleet-agent/build.sh" plan
  assert_success
  assert_output tools
  build_plan
  run "$REPO_ROOT/containers/fleet-agent/build.sh" plan
  assert_output $'base\ntools'
}

@test "build.sh plan lists the daily run's fresh base though the registry has its key (ar-11876)" {
  build_plan base tools
  FLEET_AGENT_REFRESH=1 run "$REPO_ROOT/containers/fleet-agent/build.sh" plan
  assert_success
  assert_output base
}

# A scratch checkout of the files a stage key reads, so a change can be staged and its effect on each key read.
key_repo() {
  KEYREPO="$BATS_TEST_TMPDIR/keyrepo"
  mkdir -p "$KEYREPO/containers/fleet-agent" "$KEYREPO/.local/src/installation_scripts/linux" "$KEYREPO/.local/src/agent-panel/src" \
    "$KEYREPO/.local/src/tmux/patched" "$KEYREPO/.local/lib" "$KEYREPO/.local/bin" "$KEYREPO/.local/src/fleet"
  cp "$REPO_ROOT/containers/fleet-agent/stage-key.sh" "$KEYREPO/containers/fleet-agent/"
  for f in containers/fleet-agent/Containerfile containers/fleet-agent/collect-tools.sh .local/src/installation_scripts/packages.conf \
    .local/src/installation_scripts/base_functions.sh .local/src/installation_scripts/README.md .local/src/installation_scripts/linux/install_debian.sh \
    .local/src/installation_scripts/linux/install_arch.sh .local/src/agent-panel/Cargo.toml .local/src/agent-panel/src/main.rs .local/src/fleet/Cargo.toml \
    .local/src/tmux/patched/p.patch .local/lib/say.sh .local/bin/fleet-bootstrap .local/bin/fleet-node \
    containers/fleet-agent/os-packages.sh; do
    echo "$f v1" >"$KEYREPO/$f"
  done
  ln -s ../src/target/release/agent-queue "$KEYREPO/.local/bin/agent-queue"
  printf 'ARG BASE_IMAGE=base\n# a comment\nFROM debian AS os\nRUN os-v1\nFROM ${OS_IMAGE} AS os-in\nFROM os-in AS base\nRUN base-v1\nFROM ${BASE_IMAGE} AS base-in\nFROM base-in AS tools-build\nRUN tools-v1\nFROM scratch AS tools\nFROM base-in AS image\nRUN image-v1\n' >"$KEYREPO/containers/fleet-agent/Containerfile"
  mkdir -p "$KEYREPO/tests" "$KEYREPO/.config/agent-stores"
  echo v1 >"$KEYREPO/.config/agent-stores/stores.json"
  printf '# header\ncrate .local/src/agent-panel\ncrate .local/src/fleet\ninput .local/src/Cargo.lock\ninput .config/agent-stores/stores.json\nbuild tests/deploy-bins.sh\n' >"$KEYREPO/tests/deploy-key-paths.txt"
  git -C "$KEYREPO" init -q && git -C "$KEYREPO" add -A && git -C "$KEYREPO" -c user.name=t -c user.email=t@t commit -qm init
  key() { (cd "$KEYREPO" && containers/fleet-agent/stage-key.sh "$1"); }
}

@test "the base key moves with the installer and its package lists, not with a doc, another OS's installer or the fleet-node front (ar-10569)" {
  key_repo
  b=$(key base)
  [[ $b =~ ^[0-9a-f]{16}$ ]]
  [ "$(key base)" = "$b" ]
  for f in .local/src/installation_scripts/README.md .local/src/installation_scripts/linux/install_arch.sh .local/bin/fleet-node; do
    echo changed >>"$KEYREPO/$f"; git -C "$KEYREPO" add -A
    [ "$(key base)" = "$b" ] || fail "$f moved the base key"
  done
  # the Containerfile enters a key by its stage text: a comment or the final stage moves neither key
  t=$(key tools)
  printf '# more\nRUN image-v2\n' >>"$KEYREPO/containers/fleet-agent/Containerfile"; git -C "$KEYREPO" add -A
  [ "$(key base)" = "$b" ] && [ "$(key tools)" = "$t" ] || fail "the final stage or a comment moved a key"
  sed -i 's/base-v1/base-v2/' "$KEYREPO/containers/fleet-agent/Containerfile"; git -C "$KEYREPO" add -A
  [ "$(key base)" != "$b" ] || fail "the base stage did not move the base key"
}

@test "the os key moves with packages.conf, its stage and os-packages.sh, never with the installer's scripts; base moves with it (ar-11878)" {
  key_repo
  o=$(key os) b=$(key base)
  [[ $o =~ ^[0-9a-f]{16}$ ]]
  for f in .local/src/installation_scripts/base_functions.sh .local/src/installation_scripts/linux/install_debian.sh .local/src/tmux/patched/p.patch; do
    echo changed >>"$KEYREPO/$f"; git -C "$KEYREPO" add -A
    [ "$(key os)" = "$o" ] || fail "$f moved the os key"
    [ "$(key base)" != "$b" ] || fail "$f did not move the base key"
    git -C "$KEYREPO" reset -q --hard HEAD
  done
  for f in .local/src/installation_scripts/packages.conf containers/fleet-agent/os-packages.sh; do
    echo changed >>"$KEYREPO/$f"; git -C "$KEYREPO" add -A
    [ "$(key os)" != "$o" ] || fail "$f did not move the os key"
    [ "$(key base)" != "$b" ] || fail "$f moved os but not base, which is built on it"
    git -C "$KEYREPO" reset -q --hard HEAD
  done
  sed -i 's/os-v1/os-v2/' "$KEYREPO/containers/fleet-agent/Containerfile"; git -C "$KEYREPO" add -A
  [ "$(key os)" != "$o" ] || fail "the os stage did not move the os key"
}

# os_packages <categories>... -- os-packages.sh on a packages.conf fixture, with an apt-cache that has a candidate for
# every name but `openssh`.
os_packages() {
  cat >"$SANDBOX/bin/apt-cache" <<'STUB'
#!/bin/sh
[ "$2" = openssh ] && { printf 'openssh:\n  Installed: (none)\n  Candidate: (none)\n'; exit 0; }
printf '%s:\n  Installed: (none)\n  Candidate: 1.0\n' "$2"
STUB
  chmod +x "$SANDBOX/bin/apt-cache"
  printf '%s\n' 'PACKAGES_BASIC="git openssh fd"' 'PACKAGES_BASIC_DEBIAN="build-essential git"' 'PACKAGES_BASIC_ARCH="base-devel"' \
    'PACKAGES_FLEET_DEBIAN="firefox-esr"' 'PACKAGES_GUI_DEBIAN="hyprland"' 'declare -gA PACKAGE_NAME_DEBIAN=( [fd]=fd-find )' >"$BATS_TEST_TMPDIR/packages.conf"
  run "$REPO_ROOT/containers/fleet-agent/os-packages.sh" "$BATS_TEST_TMPDIR/packages.conf" "$@"
}

@test "os-packages names a catalog's Debian packages as the installer resolves them, once each, past one apt has no candidate for (ar-11878)" {
  os_packages BASIC FLEET
  assert_success
  assert_output $'git\nfd-find\nbuild-essential\nfirefox-esr'
}

@test "the tools key moves with a crate, a file a crate embeds, the build functions, a crate link and the base, not with a test fixture (ar-10569)" {
  key_repo
  t=$(key tools)
  mkdir -p "$KEYREPO/tests/fixtures"; echo fixture >"$KEYREPO/tests/fixtures/flow.json"; git -C "$KEYREPO" add -A
  [ "$(key tools)" = "$t" ]
  for f in .local/src/agent-panel/src/main.rs .local/src/fleet/Cargo.toml .local/src/Cargo.lock .config/agent-stores/stores.json .local/src/installation_scripts/base_functions.sh \
    .local/bin/fleet-bootstrap .local/src/installation_scripts/packages.conf; do
    echo changed >>"$KEYREPO/$f"; git -C "$KEYREPO" add -A
    [ "$(key tools)" != "$t" ] || fail "$f did not move the tools key"
    git -C "$KEYREPO" reset -q --hard HEAD
  done
  run "$REPO_ROOT/containers/fleet-agent/stage-key.sh" nope
  assert_failure 2
}

# collect_tree -- a dotfiles tree with the installer's own functions and one crate link, built binaries named by $1...
collect_tree() {
  DOT="$BATS_TEST_TMPDIR/dot"
  mkdir -p "$DOT/.local/src" "$DOT/.local/bin"
  cp -r "$REPO_ROOT/.local/src/installation_scripts" "$DOT/.local/src/"
  cp -r "$REPO_ROOT/.local/lib" "$DOT/.local/"
  cp "$REPO_ROOT/.local/src/Cargo.toml" "$DOT/.local/src/"
  ln -s ../src/target/release/agent-queue "$DOT/.local/bin/agent-queue"
  # agent-core stands in for the built one: `bins crate-links` names the one link and its binary
  mkdir -p "$DOT/.local/src/target/release"
  printf '#!/bin/sh\nprintf "agent-queue\\t%%s\\n" "%s/.local/src/target/release/agent-queue"\n' "$DOT" >"$DOT/.local/src/target/release/agent-core"
  chmod +x "$DOT/.local/src/target/release/agent-core"
  local b
  for b in "$@"; do mkdir -p "$DOT/.local/src/${b%/*}" && echo bin >"$DOT/.local/src/$b" && chmod +x "$DOT/.local/src/$b"; done
}

@test "collect-tools copies every tool the installer builds to its path under .local/src, and fails naming one with no build (ar-10569)" {
  collect_tree target/release/agent-panel target/release/agent-web target/release/hub \
    target/release/hub-cases target/release/kblab target/release/timebox
  run "$REPO_ROOT/containers/fleet-agent/collect-tools.sh" "$DOT" "$BATS_TEST_TMPDIR/out"
  assert_failure 1
  assert_output --partial 'collect-tools: no build of .local/src/target/release/agent-queue'
  echo bin >"$DOT/.local/src/target/release/agent-queue" && chmod +x "$DOT/.local/src/target/release/agent-queue"
  run "$REPO_ROOT/containers/fleet-agent/collect-tools.sh" "$DOT" "$BATS_TEST_TMPDIR/out"
  assert_success
  [ -x "$BATS_TEST_TMPDIR/out/target/release/agent-panel" ]
  [ -x "$BATS_TEST_TMPDIR/out/target/release/agent-queue" ]
  [ -x "$BATS_TEST_TMPDIR/out/target/release/timebox" ]
}

@test "the Containerfile's stages are the ones build.sh builds and pulls, and its fleet steps are ones the installer has (ar-10569)" {
  cf="$REPO_ROOT/containers/fleet-agent/Containerfile"
  for st in os base tools image; do grep -qE "^FROM .* AS $st\$" "$cf" || fail "no stage $st"; done
  # each catalog the os stage installs ahead of the installer is one packages.conf has
  for c in $(sed -n 's/^ARG OS_CATALOGS="\(.*\)"$/\1/p' "$cf"); do
    grep -qE "^PACKAGES_${c}(_DEBIAN)?=" "$REPO_ROOT/.local/src/installation_scripts/packages.conf" || fail "packages.conf has no catalog $c"
  done
  run bash -c 'tail -n +1 "$1" | grep -E "^FROM" | tail -1' _ "$cf"
  assert_output --partial 'AS image'
  done_steps=$(sed -n 's/^ARG BASE_DONE=//p' "$cf")
  [ -n "$done_steps" ]
  for fn in ${done_steps//,/ }; do grep -qE "^ *step +fleet +$fn\$" "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh" || fail "fleet_steps has no step $fn"; done
}

# fa_paths <wf> <trigger>: that trigger's path lines, one a line
fa_paths() { awk -v t="  $2:" '$0 == t {p=1; next} /^  [a-z_]+:/ {p=0} p && /^      - / {sub(/^      - /, ""); print}' "$1"; }

# crate_paths <wf> <trigger>: that trigger's paths under .local/src that are in a directory with a Cargo.toml, or
# are the workspace's own Cargo.toml or Cargo.lock, or whose wildcard comes before that directory's name ends
# (.local/src/**, .local/src/hub-*/**, .local/**), so it can take in a crate
crate_paths() {
  local p d pre
  while IFS= read -r p; do
    pre=${p%%[*?[]*}
    if [ "$pre" != "$p" ] && { [[ .local/src/ == "$pre"* ]] || [[ $pre == .local/src/* && ${pre#.local/src/} != */* ]]; }; then
      printf '%s\n' "$p"
      continue
    fi
    case $p in
      .local/src/Cargo.*) printf '%s\n' "$p"; continue ;;
      .local/src/*) ;;
      *) continue ;;
    esac
    d=${p#.local/src/}
    [ ! -e "$BATS_TEST_DIRNAME/../../.local/src/${d%%/*}/Cargo.toml" ] || printf '%s\n' "$p"
  done < <(fa_paths "$1" "$2")
}

@test "fleet-agent.yml's PR trigger is the image, its build and the smoke's inputs, a subset of the push list (ar-7176)" {
  local fa="$BATS_TEST_DIRNAME/../../.github/workflows/fleet-agent.yml" p
  run fa_paths "$fa" pull_request
  set -f # the paths are literal globs
  for p in containers/fleet-agent/** .local/src/installation_scripts/** .local/bin/claude-acct tests/fleet-agent-smoke.sh tests/fleet-agy-smoke.py tests/fixtures/agy-tui/** .config/fleet-dispatch/run-types.json .github/workflows/fleet-agent.yml; do
    assert_line -- "$p"
  done
  # The tools the image only carries run on main's push, not on a PR.
  for p in .local/src/fleet-dispatch/** .local/src/agent-web/** .local/src/agent-panel/** .local/bin/skill-deploy .local/bin/wt; do
    refute_line -- "$p"
  done
  # No crate source at all, whatever the crate: it moves the tools key, so each such run compiles every tool (ar-10938).
  run crate_paths "$fa" pull_request
  assert_output ""
  # Every PR path is also a push path, so a merge that changes one still runs the smoke.
  run bash -c 'comm -23 <(sort <<<"$1") <(sort <<<"$2")' _ "$(fa_paths "$fa" pull_request)" "$(fa_paths "$fa" push)"
  assert_output ""
  run fa_paths "$fa" push
  assert_line -- ".local/src/fleet-dispatch/**"
  assert_line -- ".local/src/fleet/src/acct/**"
  # Negative control: a PR list that regrew a hot path is caught by the same read.
  awk '{print} $0 == "      - .local/bin/fleet-node" && !d {print "      - .local/src/agent-web/**\n      - .local/src/Cargo.lock\n      - .local/src/**\n      - .local/src/hub-*/**\n      - .local/**"; d=1}' "$fa" >"$BATS_TEST_TMPDIR/grown.yml"
  run fa_paths "$BATS_TEST_TMPDIR/grown.yml" pull_request
  assert_line -- ".local/src/agent-web/**"
  run crate_paths "$BATS_TEST_TMPDIR/grown.yml" pull_request
  assert_output $'.local/src/agent-web/**\n.local/src/Cargo.lock\n.local/src/**\n.local/src/hub-*/**\n.local/**'
}
