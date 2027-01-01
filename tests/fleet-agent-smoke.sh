#!/usr/bin/env bash
# fleet-agent-smoke.sh <image>: prove a fleet-agent image is a worker, the way fleet-dispatch sees one.
# Starts it with fleet-agent up on throwaway volumes, waits for systemd to finish booting (sshd and the
# user's lingering manager, which runs the lease units), then runs fleet-dispatch's own readiness probe
# (probe_hosts) over plain ssh (the ssh path itself is tests/unit/fleet_hosts.bats's). A fresh node must read
# not ready with no claude in its kit (the negative control: no peer store, no account token); the same
# node with placeholder tokens and a peer store must read ready with claude in its kit. Run by
# .github/workflows/fleet-agent.yml; never touches the fleet-agent-home volume or a real login.
#
#   fleet-agent-smoke.sh --probe   print the probe it would run, and exit (tests/unit/fleet_agent.bats)
#   fleet-agent-smoke.sh --tools   print the Rust tools it holds the image to, one a line, and exit
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)

# The probe is the one probe_hosts runs, read from its source (PROBE, a raw string on one line), so this cannot drift from it.
probe=$(sed -n 's/^.*r#"\(st=.*\)"#;.*$/\1/p' "$repo/.local/src/fleet/src/dispatch/probe.rs")
[ -n "$probe" ] || { echo "smoke: no readiness probe found in fleet's dispatch/probe.rs" >&2; exit 1; }
[ "${1:-}" != --probe ] || { printf '%s\n' "$probe"; exit 0; }

# The Rust tools the image must carry, read from their own lists and never copied here: the installer's
# (local_rust_tools) and the fronts .local/bin links into a crate's build (crate-links). A copy of the fronts
# made every PR that added one edit this file, and so run the whole image job (ar-10938).
rust_tools=$(bash -c '. "$1/.local/src/installation_scripts/base_functions.sh" && local_rust_tools' _ "$repo" | cut -d: -f1 | tr '\n' ' ')
# A CI checkout has no agent-core to ask (`agent-core bins crate-links`), so the links are read as it does: a tracked
# .local/bin link whose text is ../<dir>/target/release/<bin>, and not a link out of .local.
fronts=$(for l in "$repo"/.local/bin/*; do
  [ -L "$l" ] || continue
  case $(readlink "$l") in ../../*) ;; ../*/target/release/*) echo "${l##*/}" ;; esac
done | tr '\n' ' ')
[ -n "$rust_tools" ] && [ -n "$fronts" ] || { echo "smoke: no Rust tools read from the installer or .local/bin" >&2; exit 1; }
[ "${1:-}" != --tools ] || { tr ' ' '\n' <<<"$rust_tools$fronts" | sed '/^$/d'; exit 0; }

image=${1:?usage: fleet-agent-smoke.sh <image> | --probe | --tools}
run=smoke-$$
# Under RUNNER_TEMP on CI: a dind pod's docker sees the job's work volume, never its /tmp, and the key is bind-mounted.
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/fleet-agent-smoke.XXXXXX")
port=${SMOKE_PORT:-2299}

cleanup() {
  docker rm -f "$run" >/dev/null 2>&1 || true
  docker volume rm "$run-home" "$run-hostkeys" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

ssh-keygen -q -t ed25519 -N '' -f "$work/key"

# fleet-agent is a fleet front, and a CI checkout builds none: run the one the image under test built from this
# tree, which the tool check below holds it to carrying (crate_links lists it).
launcher=$repo/.local/bin/fleet-agent
if [ ! -x "$launcher" ]; then
  seed=$(docker create "$image")
  docker cp -L "$seed:/opt/fleet/home/.dotfiles/.local/src/target/release/fleet-agent" "$work/fleet-agent"
  docker rm "$seed" >/dev/null
  launcher=$work/fleet-agent
fi
FLEET_AGENT_NAME=$run FLEET_AGENT_KEYS=$work/key.pub FLEET_AGENT_PORT=$port FLEET_AGENT_IMAGE=$image \
  "$launcher" up
# The entrypoint prints this once its sync is done, just before it execs systemd.
timeout 300 grep -m1 -q 'fleet-agent: starting systemd' < <(docker logs -f "$run" 2>&1) ||
  { docker logs "$run" | tail -40; echo "smoke: the entrypoint never reached systemd" >&2; exit 1; }

# booted <systemctl args...>: wait for that manager to finish booting, and print its state. `is-system-
# running --wait` waits on the boot itself, but exits at once (offline) while the manager's bus is not
# up yet, and no event says when it is: so one bounded retry, BOOT_POLL_S apart.
BOOT_POLL_S=2 BOOT_TRIES=60
booted() {
  local state i
  for ((i = 0; i < BOOT_TRIES; i++)); do
    state=$(docker exec "$@" is-system-running --wait 2>/dev/null) || true
    case "$state" in running | degraded) echo "$state"; return 0 ;; esac
    sleep "$BOOT_POLL_S"
  done
  echo "${state:-no answer}"
  return 1
}
user_ctl=(-u kblack0610 -e XDG_RUNTIME_DIR=/run/user/1000 "$run" systemctl --user)
state=$(booted "$run" systemctl) ||
  { docker logs "$run" | tail -40; echo "smoke: systemd never finished booting ($state)" >&2; exit 1; }
echo "smoke: systemd $state"
docker exec "$run" systemctl is-active --quiet ssh.service ||
  { docker exec "$run" systemctl status ssh.service --no-pager >&2 || true; echo "smoke: ssh.service is not active" >&2; exit 1; }
# The user lingers, so its manager starts at boot with no login: that manager runs the lease units.
state=$(booted "${user_ctl[@]}") ||
  { docker exec "$run" systemctl status user@1000.service --no-pager >&2 || true; echo "smoke: the user manager never came up ($state)" >&2; exit 1; }
echo "smoke: user manager $state"
docker exec "${user_ctl[@]}" is-enabled --quiet fleet-lease.timer ||
  { echo "smoke: fleet-lease.timer is not enabled in the user manager" >&2; exit 1; }
# A degraded manager passes, so the log names what failed, for the next look.
docker exec "${user_ctl[@]}" --failed --no-legend --plain | sed 's/^/smoke: failed user unit: /' || true
# The entrypoint marks a container that never joined, so that timer can never take the lease.
docker exec -u kblack0610 "$run" test -e /home/kblack0610/.agent/.sync/no-lease ||
  { echo "smoke: a fresh container has no no-lease marker, so its fleet-lease.timer may take the lease" >&2; exit 1; }

# shellcheck source=../.local/lib/fleet-hosts.sh
. "$repo/.local/lib/fleet-hosts.sh"
# sq <args...> -> each argument in POSIX single quotes, space-separated, which sh, bash and zsh
# all read back literally. Not bash's %q: it leaves a leading = bare, which zsh expands to a
# command's path, so `has-session -t =<name>` exited 1 on a zsh worker and reap read every session
# there as gone (razer-laptop, 2026-11-18).
sq() {
  local a q="'" out=''
  for a in "$@"; do out+="'${a//$q/$q\\$q$q}' "; done
  printf '%s' "$out"
}
# The node's login shell is zsh, so each argument goes over single-quoted (sq); the runner has no agent-core,
# so this is plain ssh and not agent-core hosts ssh.
on_node() {
  ssh -n kblack0610@127.0.0.1 -p "$port" -i "$work/key" -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR \
    "PATH=\"\$HOME/.local/bin:\$PATH\" LANG=\"\${LANG:-C.UTF-8}\" exec env $(sq "$@")"
}

# check_probe <label> <ready 0|1> <claude in kit: yes|no> -- run the probe once and hold it to both:
# its third line (wt plus a peer store) and whether the line after `kit` names claude.
check_probe() {
  local out ready kit claude=no
  out=$(on_node sh -c "$probe" _)
  echo "$1 probe: $(tr '\n' ' ' <<<"$out")"
  ready=$(sed -n 3p <<<"$out")
  kit=$(sed -n '/^kit$/{n;p;q}' <<<"$out")
  [[ " $kit " != *" claude "* ]] || claude=yes
  [ "$ready" = "$2" ] || { echo "smoke: $1 node read ready=$ready, want $2" >&2; exit 1; }
  [ "$claude" = "$3" ] || {
    # The probe sends kit's stderr to /dev/null, so a kit that died shows only as an empty line: say why.
    echo "smoke: $1 node kit is '$kit', want claude in it: $3; fleet-dispatch kit says:" >&2
    on_node fleet-dispatch kit 2>&1 | sed 's/^/  /' >&2 || true
    exit 1
  }
}

check_probe fresh 0 no
on_node fleet-node signin | sed 's/^/  signin: /' || true

# Placeholder sign-ins, the shape `claude-acct token push` and `store-sync join` leave: a token copy per
# account (no rbw in the image, so claude-acct reads the copy) and the peer-store mark, beside the
# no-lease marker checked above.
docker exec -u kblack0610 "$run" sh -c '
  dir=${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/tokens
  mkdir -p "$dir" && chmod 700 "$dir" && touch ~/.agent/.sync/peer
  while read -r name _; do
    case "$name" in "" | "#"*) continue ;; esac
    printf "sk-ant-oat01-smoke-%s" "$name" >"$dir/$name"
  done <~/.config/claude-acct/accounts'
check_probe signed-in 1 yes

on_node sh -c 'set -e
  for t in claude tmux codex opencode pnpm uv kubectl '"$rust_tools $fronts"'; do
  command -v "$t" >/dev/null || { echo "smoke: $t is not on PATH in the image" >&2; exit 1; }; done
  claude --version; tmux -V; pnpm --version; uv --version; kubectl version --client
  for t in '"$fronts"'; do "$t" --version || { echo "smoke: $t --version failed in the image" >&2; exit 1; }; done'
echo "smoke: ok"
