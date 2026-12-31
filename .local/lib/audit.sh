# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# audit.sh - one line on the operator audit log for a change a shell tool makes (settings and
# stage-key.sh), written by `agent-core audit record` (agent_core::audit, the log's one writer; Log >
# Actions reads it):
#
#   audit_append <actor> <noun.verb> <target> <outcome> [to]
#
# outcome is "ok" or "failed: <why>"; to, when given, is what was asked, as plain text. A tool run
# by agent-web or the hub TUI (hub_core's System runner sets AGENT_AUDITED to its own pid, which
# is this tool's $PPID) writes nothing: its caller records the change under the person who asked.
# That test stays here, since only this shell knows its parent. Best effort: a change never fails
# because its line did not land, but a lost line says so, on a host with no agent-core too.
audit_append() {
  [ "${AGENT_AUDITED:-}" != "$PPID" ] || return 0
  command -v agent-core >/dev/null || { echo "audit: $2 $3 not recorded: agent-core is not on PATH" >&2; return 0; }
  agent-core audit record "$@" || true
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
