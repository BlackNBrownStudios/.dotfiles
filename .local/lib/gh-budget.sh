# shellcheck shell=bash
# The REST reserve, one home for its two readers: the gh wrapper (.local/bin/gh) refuses a read under it,
# and fleet-assess reads the budget LOW under it. The env wins, for a test.
# limit(cost): 1000 of the user token's 5,000 an hour kept for gates, agent-land and the night (2026-10-29 the fleet spent all 5,000 and every gh call failed 40 min)
: "${GH_BUDGET_RESERVE:=1000}"
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
