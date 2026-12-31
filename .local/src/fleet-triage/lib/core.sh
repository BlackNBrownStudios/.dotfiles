# shellcheck shell=bash
# fleet-triage lib/core.sh: The subcommand dispatch and the usage text.
# Function definitions only, and TRIAGE_WRITER; the entry point sources it (docs/architecture.md "Fleet code").

# The writer fleet-bench's caused rows name (their origin), and the runner name notes must see to take that
# --origin and to let it retire them (WRITER in the fleet crate's src/triage).
TRIAGE_WRITER=fleet-bench # mechanism: the runner name notes vouches an origin by, no operator choice

triage_usage() { awk 'NR > 1 { if (/^# State, config/) exit; print }' "$0"; }

triage_main() {
  case "${1:-}" in
    triage) shift; cmd_triage "$@" ;;
    -h | --help) triage_usage ;;
    *) triage_usage >&2; return 2 ;;
  esac
}
# Rust or bash: Rust, `src/triage/` beside improve | carried by: hamster P299 | system: telemetry
