#!/usr/bin/env bash
# warm.sh - the recall-warm runner (agentctl, every 15 minutes on the lease holder): `claude-recall stats
# --warm` at nice 19 in the idle IO class, then the runner's outcome, which claude-recall (Python) cannot
# declare. --warm adds what transcripts grew since the cache's last write and writes nothing when none
# grew, so the first stats read after an idle stretch fills at most 15 minutes of growth (ar-10360).
# Run by hand (no AGENTCTL_NAME) it records nothing; its exit is claude-recall's.
set -uo pipefail
# shellcheck source=../../lib/agent-proof.sh
. "$HOME/.local/lib/agent-proof.sh" || { echo "warm.sh: agent-proof.sh not found; cannot publish an outcome" >&2; exit 1; }

io=()
command -v ionice >/dev/null 2>&1 && io=(ionice -c 3)
if err=$(nice -n 19 "${io[@]}" "$(dirname "$(readlink -f "$0")")/claude-recall" stats --warm 2>&1); then
  proof_runner_outcome WORKED "claude-recall stats event cache current"
else
  rc=$?
  proof_runner_outcome FAILED "claude-recall stats --warm exit $rc: ${err:-no output}"
  exit "$rc"
fi
# Rust or bash: Rust: the recall-warm runner records its outcome from claude-recall's exit; the private recall-warm.conf that names it moves in a paired private PR | carried by: bash-glue-after-ports | system: notes
