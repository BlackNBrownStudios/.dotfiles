#!/usr/bin/env bats
# fleet-agent, the one launcher of the fleet-agent image: what `up` hands docker (the port sshd
# answers on, the volumes that hold every login, only the authorized_keys file, a cpuset so nproc
# inside is honest), that it reuses a container only when nothing it was started with changed, that
# `down` never removes a volume, and that the CI smoke still finds probe_hosts' readiness probe in
# fleet-dispatch, so a reworded probe fails here and not only in the image job.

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

@test "the smoke reads probe_hosts' readiness probe out of fleet-dispatch" {
  run "$REPO_ROOT/tests/fleet-agent-smoke.sh" --probe
  assert_success
  assert_output --partial 'test -f "$st/.sync/peer" && echo 1 || echo 0'
  assert_output --partial 'echo kit; [ "$0" = kept ] || fleet-dispatch kit'   # the smoke runs it as _, the full probe
  refute_output --partial "'\\''"
}

# push_plan <outcome>... -- a docker stub whose Nth push answers the Nth outcome: ok, 503 (ghcr's
# blob upload answer in run 48602282987), closed (the dropped upload in run 49039819659), pipe or denied.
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
  *) echo 'denied: installation does not exist'; exit 1 ;;
esac
STUB
  chmod +x "$SANDBOX/bin/docker"
}

# push_step -- the image job's Push step's run block, dedented: the test drives the step main runs.
push_step() {
  awk '/^ *- name: Push$/ { f = 1; next } f && /^ *run: \|$/ { r = 1; next } r && /^ *- name: / { exit } r { sub(/^ {10}/, ""); print }' \
    "$REPO_ROOT/.github/workflows/fleet-agent.yml"
}

@test "the image job's push sends the sha tag before latest and retries a registry 503 (ar-8852)" {
  push_plan 503 ok ok
  step=$(push_step)
  [ -n "$step" ]
  cd "$REPO_ROOT"
  IMAGE=img GITHUB_SHA=abc GH_TOKEN=t ACTOR=a PUSH_RETRY_DELAY=0 run bash -e -c "$step"
  assert_success
  assert_output --partial '::warning::push of img:abc hit a transient registry error on attempt 1 of 3'
  run grep '^push ' "$DOCKER_LOG"
  assert_output $'push img:abc\npush img:abc\npush img:latest'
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
