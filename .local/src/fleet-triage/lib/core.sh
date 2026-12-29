# shellcheck shell=bash
# fleet-triage lib/core.sh: The subcommand dispatch and the usage text.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

triage_usage() { awk 'NR > 1 { if (/^# State, config/) exit; print }' "$0"; }

triage_canary() {
  case "${1:-}" in
    queue) shift; canary_queue "$@" ;;
    retire) shift; canary_retire "$@" ;;
    *) say "usage: fleet-triage canary queue [--harness h [--model m [--effort e]] [--context full|domain|minimal]] [--max N] [--task id[,id]] [--pts n[,n]] | retire"; return 2 ;;
  esac
}

triage_main() {
  case "${1:-}" in
    triage) shift; cmd_triage "$@" ;;
    improve) shift; cmd_improve "$@" ;;
    retro) cmd_retro ;;
    canary) shift; triage_canary "$@" ;;
    -h | --help) triage_usage ;;
    *) triage_usage >&2; return 2 ;;
  esac
}
# Rust or bash: Rust, `src/bench/` beside the routes and reds it acts on | carried by: outbox P23 remainder | system: telemetry
