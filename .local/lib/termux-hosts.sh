# shellcheck shell=bash disable=SC2034
# termux-hosts.sh: the phone's way to a fleet machine, for the Termux scripts (termux-lease, termux-bins). The phone
# has no store and builds nothing, so each answer comes from a fleet machine over ssh on the tailnet: the hosts in
# TERMUX_HOSTS_FILE, one ssh destination a line, tried in order (the workstation, then razer, then whatever is pinned
# next; `termux-lease install` writes it). A host ssh cannot reach (exit 255) is skipped; the first that answers is
# the one asked.
#
#   TERMUX_LEASE_HOSTS_FILE  the host list (default ~/.config/termux-lease/hosts)

TERMUX_HOSTS_FILE="${TERMUX_LEASE_HOSTS_FILE:-$HOME/.config/termux-lease/hosts}"
# A host that does not answer in 6 s is skipped, so a sleeping laptop costs seconds. A connection that
# goes dead later (the phone changes network, the laptop sleeps) is dropped after two missed keepalives
# (fleet-hosts.sh uses the same pair), and ssh exits 255.
TERMUX_SSH_OPTS=(-o ConnectTimeout=6 -o ServerAliveInterval=6 -o ServerAliveCountMax=2 -o BatchMode=yes
  -o StrictHostKeyChecking=accept-new)

termux_hosts() { awk '!/^[[:space:]]*#/ && NF {print $1}' "$TERMUX_HOSTS_FILE"; }

# termux_reach <out> <err> <remote>: run the shell command remote on the first host that answers, its stdout into the
# file out and its stderr into err. Sets REACHED to that host and returns the remote's exit; when none answered,
# REACHED is empty, TRIED names the hosts asked, and it returns 1.
REACHED="" TRIED=""
termux_reach() {
  local out=$1 err=$2 remote=$3 h rc tried=()
  REACHED=""
  while IFS= read -r h; do
    printf 'asking %s ...\n' "$h" >&2
    # shellcheck disable=SC2029 # remote is a command for the host's shell, built by the caller
    ssh "${TERMUX_SSH_OPTS[@]}" "$h" "$remote" </dev/null >"$out" 2>"$err"; rc=$?
    [ "$rc" = 255 ] && { tried+=("$h"); continue; }
    REACHED=$h
    return "$rc"
  done < <(termux_hosts)
  TRIED=${tried[*]:-none listed in $TERMUX_HOSTS_FILE}
  return 1
}
# Rust or bash: Bash: bootstrap, runs on the phone before any Rust binary is there | carried by: stays | system: none
