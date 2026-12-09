# shellcheck shell=bash
# agent-ask lib/store.sh: The ask store as the verbs read it: load_ask into ASK, the field drops, the parked check, option naming and the reply readers through the native core (`agent-ask store`), the file listing, and the change signal.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_store <op> [flags] -- [words]: the native core, agent-core's Ask (`agent-ask store`, the Rust
# front: .local/src/fleet/src/ask/). It is the one reader of an ask file that the verbs ported to Rust
# use, so a rule such as which option an answer names has one home. A bare `--` ends the flags, so a
# word that opens with `--` is a word. The front's failure is the caller's (the unbuilt front:
# cargo build --release --locked --manifest-path .local/src/fleet/Cargo.toml).
ask_store() { local op="$1"; shift; "$ASK_BIN/agent-ask" store "$op" "$@"; }

# answer_picks <ask json lines>: {ask id: option} for each answer to an ask with options that names
# exactly one of them: the option itself, one with a note ("a (human: ...)", "b: go with the recs")
# or free text typed in a session (its "in session: " stamp dropped). The rest carry no label, and a
# reader treats such an ask as unscorable rather than comparing its text. judge-eval reads it.
answer_picks() {
  ask_store picks < <(jq -r 'select((.answer // "") != "" and (.options // "") != "")
                  | [.id, .options, (.answer | gsub("[\t\n]"; " "))] | @tsv' <<<"$1") |
    jq -Rsc 'split("\n") | map(select(length > 0) | split("\t") | {(.[0]): .[1]}) | add // {}'
}

# live_rules: the cells the judge answers now, `<type>@<level>`, one per line. judge-eval reads it.
live_rules() { ask_store live-rules; }

load_ask() {
  ASK=()
  local line k
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in *': '*) ;; *) continue ;; esac
    k="${line%%: *}"
    [ -n "$k" ] && [ -z "${ASK[$k]+x}" ] && ASK[$k]="${line#*: }"
  done < "$1"
}

# queue_changed: the queue's one change signal. fleet-state.path watches this file, so a post,
# answer or cancel refreshes the fleet state document (and the phone) within seconds, not at
# the next 10-minute pass. The asks sit a directory down, where a watch on the root sees nothing.
# A signal, never a verb's result: a front that cannot touch it says why on stderr, and the next
# pass reads the change.
queue_changed() { ask_store queue-changed || true; }

# drop_field <file> <key>...: remove those keys' lines in one locked rewrite, so a stale value
# cannot outlive its verdict. The temp file sits beside the ask (ask_files reads only `*.md`), so
# the rename is on one filesystem: from /tmp, a tmpfs, it was a copy that a killed judge could
# leave cut short.
drop_field() { ask_store drop -- "$@"; }

# drop_lines <file> <key>...: drop_field's rewrite, for a caller that already holds the project's lock.
drop_lines() { ask_store drop --held -- "$@"; }

# ask_files <project|--all>: the ask files, one path a line.
ask_files() {
  # $1 = project | --all  -> newline list of ask file paths
  if [ "${1:-}" = "--all" ]; then
    find "$ASKS_ROOT" -mindepth 2 -maxdepth 2 -name '*.md' 2>/dev/null
  else
    find "$ASKS_ROOT/$1" -mindepth 1 -maxdepth 1 -name '*.md' 2>/dev/null
  fi
}

# is_parked <file>: a pending ask whose parked_until is still ahead (the clock the native core reads).
# The core says "not parked" with exit 1 and nothing else; any other failure (a front that cannot run)
# holds the ask as parked, so a sweep leaves alone what it cannot read.
is_parked() { local rc=0; ask_store parked -- "$1" || rc=$?; [ "$rc" -ne 1 ]; }

# named_options <options> <text>: each option of `a|b|c` that <text> names, case insensitive, one per
# line; nothing when it names none. The rule and its cases: agent-core's asks::named_options.
named_options() { ask_store named-options -- "$1" "$2"; }

# named_option <options> <text>: the one option <text> names; nothing when it names none or more than one.
named_option() { ask_store named-options --one -- "$1" "$2"; }

# ask_decision_line <file> <answer said>: the ask's question, the answer and the meaning of the option
# its first word picks, on one line.
ask_decision_line() { ask_store decision-line -- "$1" "$2"; }

# The reply readers (fleet src/ask/reply.rs, where each rule and its history live): settle-session,
# the judge review and the relay proof read the human's reply through them.
# not_an_answer <message>: true when the message cannot answer a free-text ask (a slash command or
# a question). A store failure reads as no answer, so the message is never recorded as one.
not_an_answer() { local rc=0; ask_store not-an-answer -- "$1" || rc=$?; [ "$rc" -ne 1 ]; }
# agrees <message>: true when the reply agrees with a recommendation; a store failure agrees with nothing.
agrees() { ask_store agrees -- "$1"; }
# picked_option <options> <message>: the one option the message picks, else nothing.
picked_option() { ask_store picked -- "$1" "$2"; }
# quote_picks <ask file> <option> <quote>: true when the human's words pick <option>; else prints
# why, rc 1 when they name another option, 2 when they name none and miss its note; any other rc is
# a store error, said on stderr.
quote_picks() { ask_store quote-picks -- "$1" "$2" "$3"; }
