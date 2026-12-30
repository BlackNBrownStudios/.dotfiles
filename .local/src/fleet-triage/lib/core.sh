# shellcheck shell=bash
# fleet-triage lib/core.sh: The subcommand dispatch and the usage text.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

triage_usage() { awk 'NR > 1 { if (/^# State, config/) exit; print }' "$0"; }

# retro_rows <outcome part> <part>: the native retro's guard rows (stdin) through board_upsert and
# upsert_report, until P297 ports them; 3 when board_upsert itself failed (src/triage/retro_run.rs).
retro_rows() {
  local rows
  rows=$(cat)
  # A guard row is fleet-bench's, as triage's are: notes takes its --origin and --cause only from the runner it names.
  AGENTCTL_NAME=$TRIAGE_WRITER board_upsert "$rows" || return 3
  upsert_report "$rows" "$1" "$2"
}

triage_main() {
  case "${1:-}" in
    triage) shift; cmd_triage "$@" ;;
    retro-rows) shift; retro_rows "$@" ;;
    -h | --help) triage_usage ;;
    *) triage_usage >&2; return 2 ;;
  esac
}
# Rust or bash: Rust, `src/triage/` beside improve | carried by: hamster P299 | system: telemetry
