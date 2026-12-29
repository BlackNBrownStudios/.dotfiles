# shellcheck shell=bash disable=SC2034 # RUNNERS_HOLD_DIR and RUNNERS_HELD are read by the scripts that source this
# runners-hold.sh - the agent-hold resources that stop oneshot runner starts, and their one reader.
# agentctl@.service checks the same two in its ExecCondition (there %l is this host):
#   runners          every machine: `agent-hold set runners "<why>"` (a session adds --until), lifted by `agent-hold release runners`
#   runners.<host>   this machine only: session-snapshot sets it before a reboot, while the fleet lease
#                    moves the singletons to another machine. <host> is `uname -n` to its first dot,
#                    systemd's %l and fleet-lease's name for the machine.
# Persistent runners, CRITICAL=yes EFFECT=none ones and fleet-dispatch (HOLD_SELF=yes: it reads the hold itself and
# only settles ended sessions under it) start through either. Sourced by agentctl, agentctl-inbox-triage,
# session-snapshot and fleet-dispatch.

RUNNERS_HOLD_HOST="runners.$(uname -n | cut -d. -f1)"
RUNNERS_HOLDS=(runners "$RUNNERS_HOLD_HOST")
# shellcheck source=agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
# Tried quietly at load: agentctl sources this on every worker, jq or not, and runners_held reads no dir. A
# reader of RUNNERS_HOLD_DIR resolves it loudly when the load could not (agentctl-inbox-triage).
RUNNERS_HOLD_DIR="${AGENT_HOLD_DIR:-$(store_dir holds 2>/dev/null)}"
RUNNERS_HOLD_BIN="${RUNNERS_HOLD_BIN:-$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/agent-hold}"   # a caller that reads its other holds through another agent-hold sets it first (fleet-dispatch)
RUNNERS_HELD=""   # the resource the last runners_held found held, for a caller that is not a subshell

# runners_held: exit 0 while a runners hold stops oneshot starts, its `held: <res> ...` line on stdout;
# 1 while none does; 2 when a check could not run, said on stderr. Only check's exit 1 is a hold, as
# in agentctl@.service, so a broken agent-hold stops no start, and agentctl liveness reports it.
runners_held() {
    local r rc ret=1
    RUNNERS_HELD=""
    for r in "${RUNNERS_HOLDS[@]}"; do
        rc=0
        "$RUNNERS_HOLD_BIN" check "$r" --no-caller 2>/dev/null || rc=$?
        case "$rc" in
            0) ;;
            1) RUNNERS_HELD="$r"; return 0 ;;
            *) printf 'agent-hold check %s failed (exit %s)\n' "$r" "$rc" >&2; ret=2 ;;
        esac
    done
    return "$ret"
}

# runners_held_res <held line> -> the resource a `held: <res> since ...` line names.
runners_held_res() { local l="${1#held: }"; printf '%s\n' "${l%% *}"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
