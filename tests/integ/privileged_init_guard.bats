#!/usr/bin/env bats
# privileged-init-guard.py: an agent session on the workstation starts no privileged container that runs its own
# systemd (ask MA3aHU, ar-13536). No container starts: docker and podman are stubs that answer `image inspect` only
# and log every call. The host is set per test.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOKS="$BATS_TEST_DIRNAME/../../.claude/hooks"
  GUARD="$HOOKS/privileged-init-guard.py"
  export HOOK_HOSTNAME=cachyos-x8664-main
  export CALLS="$BATS_TEST_TMPDIR/calls"
  unset DOCKER_HOST
  : >"$CALLS"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/docker" <<'SH'
#!/bin/sh
echo "$*" >>"$CALLS"
[ "$1 $2" = "image inspect" ] || exit 64
case $3 in
  hc2604-systemd) echo '[{"Config":{"Cmd":["/sbin/init"]}}]' ;;
  plain-name) echo '[{"Config":{"Entrypoint":null,"Cmd":["/lib/systemd/systemd"]}}]' ;;
  entry-init) echo '[{"Config":{"Entrypoint":["/usr/sbin/init"],"Cmd":null}}]' ;;
  entry-script) echo '[{"Config":{"Entrypoint":["/entrypoint.sh"],"Cmd":["/sbin/init"]}}]' ;;
  s6) echo '[{"Config":{"Entrypoint":["/init"],"Cmd":null}}]' ;;
  debian | not-systemd) echo '[{"Config":{"Entrypoint":null,"Cmd":["bash"]}}]' ;;
  garbled) echo 'not json' ;;
  *) echo "No such image: $3" >&2; exit 1 ;;
esac
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/docker"
  cp "$BATS_TEST_TMPDIR/bin/docker" "$BATS_TEST_TMPDIR/bin/podman"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'privileged-init-guard:'; }
allowed() { assert_success; assert_output ''; }

each() { # each <denied|allowed>: every command on stdin
  local c
  while IFS= read -r c; do
    echo "# $c"
    run at "$c"
    "$1"
  done
}

@test "the 2027-01-01 command is denied on the workstation and names razer-laptop over ssh" {
  run at 'docker run -d --name hc2604-sd --privileged --cgroupns=private --tmpfs /run --tmpfs /tmp -v /var/lib/docker hc2604-systemd'
  denied
  assert_output --partial '/sbin/init, from the image'
  assert_output --partial 'ssh razer-laptop docker run --privileged'
  run cat "$CALLS"
  assert_output 'image inspect hc2604-systemd'
}

@test "the image's own Entrypoint or Cmd decides when the line names no init" {
  each denied <<'CMDS'
docker run -d --privileged hc2604-systemd
docker run --privileged plain-name
docker run --privileged entry-init
docker run --privileged entry-init --unit=multi-user.target
docker run --privileged entry-script
docker run --privileged --entrypoint= hc2604-systemd
docker run --privileged --entrypoint '' hc2604-systemd
podman run --privileged plain-name
CMDS
}

@test "init or systemd as the command or --entrypoint is denied, whatever the image" {
  each denied <<'CMDS'
docker run --privileged debian /sbin/init
docker run --privileged debian init
docker run --privileged entry-script /lib/systemd/systemd --system
docker run --privileged --entrypoint /sbin/init debian
docker run --privileged --entrypoint=/usr/lib/systemd/systemd debian --system
CMDS
}

@test "an image that is not here is judged by its name" {
  each denied <<'CMDS'
docker run --privileged ghcr.io/x/debian-systemd:13
docker create --privileged jrei/Systemd-ubuntu
CMDS
  each allowed <<'CMDS'
docker run --privileged ghcr.io/x/debian:13
docker run --privileged ghcr.io/x/debian-systemd:13 bash -c 'echo hi'
CMDS
}

@test "every way to write the command is read" {
  each denied <<'CMDS'
docker container run --privileged hc2604-systemd
docker create --privileged=true hc2604-systemd
docker run -dit --privileged hc2604-systemd
docker run -itv /a:/b --privileged hc2604-systemd
docker run --privileged -h box hc2604-systemd
docker run --privileged -h box debian /sbin/init
docker run -p8080:80 -e A=b --privileged -- hc2604-systemd
docker --log-level debug run --privileged hc2604-systemd
docker -H unix:///var/run/docker.sock run --privileged hc2604-systemd
sudo docker run --privileged hc2604-systemd
/usr/bin/docker run --privileged hc2604-systemd
timeout 60 docker run --privileged hc2604-systemd
cd /w && docker run --privileged hc2604-systemd
bash -c 'docker run --privileged hc2604-systemd'
docker rm -f x; docker run --privileged hc2604-systemd
CMDS
}

@test "without --privileged, or with a command that is not init, it passes (negative control)" {
  each allowed <<'CMDS'
docker run -d hc2604-systemd
docker run --privileged=false hc2604-systemd
docker run hc2604-systemd --privileged
docker run --name --privileged hc2604-systemd
docker run --privileged hc2604-systemd bash -c 'systemctl --version'
docker run --privileged --entrypoint bash hc2604-systemd -c true
docker run --privileged --entrypoint bash entry-init
docker run --privileged --entrypoint '' entry-init bash
docker run --privileged debian
docker run --privileged --init debian
docker run --privileged -v /run/systemd:/run/systemd --name systemd debian
docker run --privileged not-systemd
docker run --privileged debian git init
docker run --privileged s6
docker exec --privileged hc2604-systemd init
docker run --privileged
echo docker run --privileged hc2604-systemd
git commit -m 'docker run --privileged hc2604-systemd'
CMDS
}

@test "a run on another daemon or over ssh passes" {
  each allowed <<'CMDS'
ssh razer-laptop docker run -d --privileged hc2604-systemd
ssh razer-laptop 'docker run -d --privileged hc2604-systemd'
docker -H ssh://razer-laptop run --privileged hc2604-systemd
docker --context razer run --privileged hc2604-systemd
DOCKER_HOST=ssh://razer-laptop docker run --privileged hc2604-systemd
CMDS
  run cat "$CALLS"
  assert_output ''
}

@test "the same command passes on another host" {
  HOOK_HOSTNAME=razer-laptop run at 'docker run -d --privileged hc2604-systemd'
  allowed
}

@test "an inspect it cannot read allows the command (fail-open)" {
  run at 'docker run --privileged garbled'
  allowed
}

@test "walker-guards.py runs it with the others" {
  GUARD="$HOOKS/walker-guards.py"
  run at 'docker run -d --privileged hc2604-systemd'
  denied
}
