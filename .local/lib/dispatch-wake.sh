# shellcheck shell=bash
# dispatch-wake.sh - the one wake signal for fleet-dispatch (plan dispatch-event-wake, phase 2).
#
#   . dispatch-wake.sh; dispatch_wake <why>
#
# Rewrites ~/.agent/dispatch/.wake, which fleet-dispatch-kick.path watches: each write starts one
# `fleet-dispatch kick` (agentctl@fleet-dispatch-kick.service), the fast start-only path. systemd drops a
# write that lands while a kick runs, so the kick runs another round while .wake moved, and names the words
# written here, `<epoch> <why>`, on each outcome line it logs (cmd_kick, kick_wake). A writer is anything that
# frees a slot or adds something to start: agent-queue (an add, an item closed), agent-hold (a release),
# agent-ask (an answer that releases held items), store-sync (a pull that changed queue/ on the lease holder),
# fleet-dispatch record (a worker's close or add, read on the lease holder: worker_wake), a fleet-sessions
# write of the state document (its live count dropped: a session that just finished is live in it until a
# write drops it), schedules-sync's PR sync (a PR merged or closed, or a red head: a session parked on it
# resumes, unpark_pr_waits). The 15-minute `fleet-dispatch run` stays the resync that catches a wake the rounds missed.
#
# Never fails and never waits: a wake that is not written is read by the next timed pass.
# shellcheck source=agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
dispatch_wake() {
  local d
  d="${FLEET_DISPATCH_DIR:-$(store_dir dispatch --write 2>/dev/null)}" || return 0
  [ -d "$d" ] || mkdir -p "$d" 2>/dev/null || return 0
  printf '%(%s)T %s\n' -1 "$*" > "$d/.wake" 2>/dev/null || true
}
