# shellcheck shell=bash
# agent-queue lib/plan.sh: phases_resolve, used by show, set, move and phases-resolve --all, which fleet-dispatch reap runs.
# add --plan itself is Rust (fleet src/queue/planadd.rs). Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# phases_resolve <file> [keep-after] -- an item add --plan filed follows its plan's lines as they read now:
# phases:, phase_keys: and a queued item's after: (unless keep-after, a start), the store op phases-resolve
# (fleet src/queue/phaseresolve.rs, which says what it does and why). Called with the lock held; the op reads
# the plan through `glue plan-phases`. AQ_RESOLVE_QUIET: a line it cannot follow is not said. A write arms
# the store hook, as a show, a read verb, arms none of its own.
phases_resolve() {
  local rc=0
  item_write_ok "$1"
  aq_store phases-resolve "$1" ${2:+keep-after} --held ${AQ_RESOLVE_QUIET:+--quiet} --glue "$SPLIT_DIR/agent-queue" 8>&- || rc=$?
  case $rc in
    0) store_hook ;;
    1) ;;
    *) store_rc "$rc" ;;
  esac
}

# phases-resolve --all -- phases_resolve on every queued plan item, each under the lock the op takes:
# fleet-dispatch reap runs it once a pass, so an edited plan line reaches its item with no reader (ar-7789).
cmd_phases_resolve() {
  [ "${1:-}" = --all ] && [ $# = 1 ] || die "usage: agent-queue phases-resolve --all"
  aq_store phases-resolve --all --glue "$SPLIT_DIR/agent-queue" 8>&- || store_rc $?
}
