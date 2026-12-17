# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# fan-out.sh - fan_out, the one bounded parallel fan-out: fleet-dispatch's reap_prs, trainee_rows and
# harness-ready, fleet-hosts.sh's _fh_panel_walk and forge-pr.sh's so_forgejo_pages run on it, where each
# kept its own temp dir, subshell and wait -n loop (ar-10063).
#
# fan_out MAX CMD [ARG...] -- ITEM... -> CMD ARG... ITEM for each item, at most MAX at once (0: all at
# once), each job's stdout in a file of its own, printed in item order once every job is done. A file per
# job, never one shared pipe: a row line can pass PIPE_BUF, and two jobs' writes could tear it. Fails 1
# when a job failed (the outputs still print), 2 on a call with no CMD or no `--`. The body is a subshell, so its
# wait -n and wait see these jobs alone, never a job of the caller's, and its variables never shadow the
# caller's locals, which the jobs see (trainee_rows' load_extras tables). Each job reads /dev/null; its
# stderr is the caller's. With no temp dir the jobs run one at a time, never an empty answer.
fan_out() (
  _fo_max=$1
  shift
  _fo_cmd=()
  while [ $# -gt 0 ] && [ "$1" != -- ]; do _fo_cmd+=("$1"); shift; done
  [ "${1:-}" = -- ] && [ ${#_fo_cmd[@]} -gt 0 ] || { echo "fan_out: usage: fan_out MAX CMD [ARG...] -- ITEM..." >&2; exit 2; }
  shift
  _fo_rc=0
  if ! _fo_d=$(mktemp -d "${TMPDIR:-/tmp}/fan-out.XXXXXX"); then
    for _fo_item; do "${_fo_cmd[@]}" "$_fo_item" </dev/null || _fo_rc=1; done
    exit "$_fo_rc"
  fi
  _fo_n=0 _fo_i=0
  for _fo_item; do
    if [ "$_fo_max" -gt 0 ] && [ "$_fo_n" -ge "$_fo_max" ]; then wait -n; _fo_n=$((_fo_n - 1)); fi
    { "${_fo_cmd[@]}" "$_fo_item" >"$_fo_d/$_fo_i" </dev/null || : >"$_fo_d/failed"; } &
    _fo_n=$((_fo_n + 1)) _fo_i=$((_fo_i + 1))
  done
  wait
  for ((_fo_i = 0; _fo_i < $#; _fo_i++)); do cat "$_fo_d/$_fo_i" 2>/dev/null || _fo_rc=1; done
  [ ! -e "$_fo_d/failed" ] || _fo_rc=1
  rm -rf "$_fo_d"
  exit "$_fo_rc"
)
