# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# shepherd-stores.sh - the two stores fleet-sessions and fleet-shepherd both read, resolved once
# for both through agent-store.sh, each with the override a test sets:
#
#   LEDGER      the shepherd ledger (watch.log, the lease, the pass state): $FLEET_SHEPHERD_DIR,
#               else the shepherd store
#   PARKED_DIR  claude-acct park's files, one per parked session: $CLAUDE_ACCT_PARKED_DIR, else
#               the parked store
#   TAKEOVERS   the shepherd's takeover ledger in LEDGER (takeover_sample writes it): close\t<branch, or a canary's item slug>\t<epoch>\t<sid>
#               for each window closed for takeover, page\t<sid>\t<fact>\t<epoch> for each failed takeover, paged once
#               until the session works again (takeover_unpage drops the line; one written before ar-8341 has no epoch).
#               fleet-sessions reads the page lines into each row's takeover_paged (the fleet crate's src/sessions/board.rs json_rows).
#   shepherd_has_label <sid> <label>   whether the ledger's labels file for session <sid> carries <label>
#
# Sourcing returns 2 when the registry cannot name either store, so the caller exits on it.

# shellcheck source=agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
LEDGER="${FLEET_SHEPHERD_DIR:-$(store_dir shepherd)}" || return 2
PARKED_DIR="${CLAUDE_ACCT_PARKED_DIR:-$(store_dir parked)}" || return 2
TAKEOVERS="$LEDGER/.takeover"

shepherd_has_label() { grep -qxF "$2" "$LEDGER/labels/$1" 2>/dev/null; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
