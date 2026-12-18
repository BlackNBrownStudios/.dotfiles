# shellcheck shell=bash
# hook.bash - the BASH_ENV of a traced run (tests/run-bats.sh with FN_TRACE=1): every bash process the
# run starts, bats and each script a test runs, sources it, and it records the repo functions each
# test file reaches, `<path>\t<function>` a line, into $PICK_TRACE_DIR/<the file under tests/, / as %>.trace
# (not .bats: a scan of tests/ for test files would take the trace directory for a test directory).
# tests/fn-trace.sh builds the function-to-test map pick.sh reads from those files
# (tests/pick-trace.sh, test_pick_trace).
#
# A function is recorded when it returns, or when a process or subshell ends with it on the stack: by
# `exit`, wrapped to write the stack first; by set -e, through an ERR trap (set -E carries it into
# functions); or at an EXIT action a script sets, which the `trap` wrapper runs after the recorder, with
# the exit status it would have seen (agent-queue's core.sh sets one). The hook sets no EXIT trap of its
# own: in a non-interactive bash any EXIT trap makes bash catch TERM and the other terminating signals,
# and a TERM that lands just before an `exec` is then lost, so the exec'd program runs on
# (path_trace.bats' kill test hung at its timeout under trace; 268 of 300 kills lost in a repro, 0 without
# the trap). functrace (set -T) makes the RETURN trap fire in every function, so no repo script may set a
# RETURN trap of its own (tests/lint.sh rule 8): it would replace this one, and under functrace it fires
# on each nested return. Limits: a process started with a cleared environment (env -i, which the map
# builder marks the test for), a copy of a repo script outside the repo that sandbox_split_tool did not
# make (PICK_TRACE_COPIES), a script run by sh or zsh, a function a process ends inside by a signal, or a
# script that sets an ERR trap of its own (none does; set -E would carry it into its functions) is not
# recorded, or not fully. A path outside the repo is resolved here (a link in a sandbox); a link or `..`
# inside it by the map builder. Each function is written once a process. It lives in a directory of its
# own so run-bats.sh can keep its frames out of bats' failure traces (BATS_DEBUG_EXCLUDE_PATHS).
[ -n "${PICK_TRACE_DIR-}" ] && [ -n "${PICK_TRACE_ROOT-}" ] || return 0
declare -gA _PICK_TRACE_SEEN=() _PICK_TRACE_REAL=()
# _pick_trace <first frame> [<end frame>]: write the repo frames from the first index of the stack to the
# end one (default: all) that this process has not written yet, the script's top level (main) and `source`
# left out, for the test file this process runs. A `bash -c` process has no main frame, so its bottom
# frame is a function.
_pick_trace() {
  local _pt_t=${BATS_TEST_FILENAME-} _pt_i _pt_n=${#FUNCNAME[@]} _pt_s _pt_f _pt_out=
  [ "${FUNCNAME[_pt_n - 1]}" != main ] || _pt_n=$((_pt_n - 1))
  [ "${2:-$_pt_n}" -ge "$_pt_n" ] || _pt_n=$2
  case $_pt_t in "$PICK_TRACE_ROOT"/tests/*) _pt_t=${_pt_t#"$PICK_TRACE_ROOT"/tests/} ;; *) return 0 ;; esac
  for ((_pt_i = $1; _pt_i < _pt_n; _pt_i++)); do
    _pt_s=${BASH_SOURCE[_pt_i]} _pt_f=${FUNCNAME[_pt_i]}
    [ -z "${_PICK_TRACE_SEEN["$_pt_s $_pt_f"]+x}" ] || continue
    _PICK_TRACE_SEEN["$_pt_s $_pt_f"]=1
    [ -n "$_pt_f" ] && [ "$_pt_f" != source ] || continue
    case $_pt_s in /*) ;; *) _pt_s=$PWD/$_pt_s ;; esac
    case $_pt_s in
      "$PICK_TRACE_ROOT"/*) ;;
      *)
        # `|| :`: a frame whose directory the test removed fails readlink, and as the last command of
        # an || list that failure would end a set -e process the untraced run lets go on (validation).
        [ -n "${_PICK_TRACE_REAL[$_pt_s]+x}" ] || _PICK_TRACE_REAL[$_pt_s]=$(_pick_trace_real "$_pt_s") || :
        _pt_s=${_PICK_TRACE_REAL[$_pt_s]}
        ;;
    esac
    case $_pt_s in
      "$PICK_TRACE_ROOT"/tests/* | "$PICK_TRACE_ROOT"/.git/*) ;;
      "$PICK_TRACE_ROOT"/*) _pt_out+=${_pt_s#"$PICK_TRACE_ROOT"/}$'\t'$_pt_f$'\n' ;;
    esac
  done
  [ -z "$_pt_out" ] || printf '%s' "$_pt_out" >>"$PICK_TRACE_DIR/${_pt_t//\//%}.trace" 2>/dev/null || :
}
# _pick_trace_real <path outside the repo>: the file it is, and a file of a copy of a repo directory
# (PICK_TRACE_COPIES, `<copy>/\t<repo dir>/` lines, set by sandbox_split_tool) as the repo file it copies:
# a test that runs agent-queue from $SANDBOX/src recorded none of its calls (validation of P5).
# No here-string: it can need TMPDIR, which a test may have removed.
_pick_trace_real() {
  local _pt_r _pt_m=${PICK_TRACE_COPIES-} _pt_l
  _pt_r=$(readlink -f -- "$1" 2>/dev/null) || :
  while [ -n "$_pt_m" ]; do
    _pt_l=${_pt_m%%$'\n'*}
    if [ "$_pt_l" = "$_pt_m" ]; then _pt_m=; else _pt_m=${_pt_m#*$'\n'}; fi
    case $_pt_l in *$'\t'*) ;; *) continue ;; esac
    case $_pt_r in "${_pt_l%%$'\t'*}"*) _pt_r=${_pt_l#*$'\t'}${_pt_r#"${_pt_l%%$'\t'*}"}; break ;; esac
  done
  printf '%s' "$_pt_r"
}
# The test's file is made at load, even if it stays empty: tests/fn-trace.sh reads a test with no file
# as not run.
case ${BATS_TEST_FILENAME-} in
  "$PICK_TRACE_ROOT"/tests/*) _pt_t=${BATS_TEST_FILENAME#"$PICK_TRACE_ROOT"/tests/} && : >>"$PICK_TRACE_DIR/${_pt_t//\//%}.trace" 2>/dev/null || : ;;
esac
unset _pt_t
set -T
# The trap's own text passes over a function this process has seen return, so each one costs a call
# once. The trap runs in the returning function's frame, so it is frame 1 inside _pick_trace. The key's
# leading space keeps the stack of a top-level `source` from being an empty subscript.
builtin trap '[[ -n ${_PICK_TRACE_SEEN["${BASH_SOURCE[0]-} ${FUNCNAME[0]-}"]+x} ]] || _pick_trace 1 2' RETURN
# ERR fires on each failed command outside a condition, so the stack a set -e process dies with is written
# before it goes; elsewhere it costs a walk of the stack and writes nothing new. bash keeps $? across it.
set -E
builtin trap '_pick_trace 1' ERR
_pick_trace_rc() { return "$1"; }
# exit: the builtin, after writing the stack it exits with (frame 2, its caller's, on). The status is
# the one given, or the last command's, as the builtin's.
exit() {
  local _pt_rc=$?
  _pick_trace 2
  builtin exit "${@:-$_pt_rc}"
}
# trap: the builtin, except that an action set on EXIT keeps the recorder ahead of it, for a process
# that ends without `exit` with a function on its stack. The action runs in both branches of an if on
# the saved status, so its first command reads the exit status in $? and set -e cannot stop the trap
# before it runs. `trap - EXIT` and `trap '' EXIT` go to the builtin.
trap() {
  local _pt_a _pt_s
  [ "${1-}" != -- ] || shift
  case ${1-} in - | [!-]* | '') ;; *) builtin trap "$@"; return ;; esac
  [ $# -ge 2 ] || { builtin trap "$@"; return; }
  _pt_a=$1
  shift
  for _pt_s; do
    case ${_pt_s^^} in
      EXIT | SIGEXIT | 0)
        if [ "$_pt_a" = - ] || [ -z "$_pt_a" ]; then
          builtin trap -- "$_pt_a" EXIT
        else
          builtin trap "_pick_trace_x=\$?; _pick_trace 1; if _pick_trace_rc \"\$_pick_trace_x\"; then
$_pt_a
else
$_pt_a
fi" EXIT
        fi
        ;;
      *) builtin trap -- "$_pt_a" "$_pt_s" ;;
    esac
  done
}
