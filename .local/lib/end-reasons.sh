# shellcheck shell=bash
# end-reasons.sh -- the end and cause lists (end-reasons.conf) and the checks over them, which every bash reader sources:
# agent-queue (Ends::end_refusal for move --end and set end_reason=; move's lane_outcome, fleet src/queue/moveverbs.rs), fleet-dispatch (settle_row), fleet-bench and judge-eval.
#
# The lists are data, in end-reasons.conf beside this file (a stow link is followed to find it).
_end_reasons_lib="${BASH_SOURCE[0]}"
[ ! -L "$_end_reasons_lib" ] || _end_reasons_lib="$(readlink -f "$_end_reasons_lib")"
# shellcheck source=end-reasons.conf
. "${_end_reasons_lib%/*}/end-reasons.conf"
unset _end_reasons_lib

# The ends of a canary or trainee run that say nothing about the model (UNRATED_ENDS and a timeout: a timeout rates as
# before for a Claude run, but a ladder run's pass rate grades the diff a finished session left and its minutes already
# show a slow model) are the `outside_ends` of those run types in run-types.json, read through lib/run-types.sh: the
# canary scores such a run not run (pass null), and it is queued again, never closed ok or filed as a model redo
# (fleet-dispatch canary-close, trainee-reject --end).

# unrated_end <end_reason> -- 0 when that end says nothing about the model.
unrated_end() { case " $UNRATED_ENDS " in *" ${1:-none} "*) return 0 ;; *) return 1 ;; esac; }

# unrated_json -- UNRATED_ENDS as a JSON array, for jq (--argjson, or spliced into a def).
unrated_json() { local s; printf -v s '"%s",' $UNRATED_ENDS; printf '[%s]' "${s%,}"; }

# unrated_cause <cause> -- 0 when a run with that cause is counted and never scored.
unrated_cause() { case " $UNRATED_CAUSES " in *" ${1:-none} "*) return 0 ;; *) return 1 ;; esac; }
# Rust or bash: Rust: a Rust twin already holds the rule, so the lib goes with its last bash reader | carried by: outbox: delete each shared rule lib with a Rust twin | system: dispatch
