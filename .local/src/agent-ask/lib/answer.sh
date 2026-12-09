# shellcheck shell=bash
# agent-ask lib/answer.sh: Taking an answer in: answer, said, return, cancel and settle-session, with the relay proof, the audit and the judge review of an answer.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# word_in <word> <text> [var]: true when <word> occurs in <text> as a whole word, as `grep -wF`
# reads it: at some occurrence, the character on each side is not a letter, digit or underscore.
# With <var>, the caller's variable of that name gets the offset of the first such occurrence
# (picked_option reads the words before it).
word_in() {
  local w="$1" h="$2" v="${3:-}" off=0 rest pre i
  [ -n "$w" ] || return 1
  while rest="${h:off}"; [[ "$rest" == *"$w"* ]]; do
    pre="${rest%%"$w"*}"; i=$((off + ${#pre}))
    { [ "$i" -eq 0 ] || [[ "${h:i-1:1}" != [[:alnum:]_] ]]; } &&
      [[ "${h:i+${#w}:1}" != [[:alnum:]_] ]] && { [ -z "$v" ] || printf -v "$v" '%s' "$i"; return 0; }
    off=$((i + 1))
  done
  return 1
}

# close_ask <status> <id> [reason...]: cancel, from the CLI or the questions panel's drop.
close_ask() {
  local to="$1" id="${2:-}"; shift 2 2>/dev/null || shift $#
  [ -n "$id" ] || { echo "usage: agent-ask cancel <id> [reason...]" >&2; return 2; }
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  fm_set "$f" status "$to"
  fm_set "$f" closed_at "$(now_iso)"
  [ $# -gt 0 ] && fm_set "$f" closed_reason "$(oneline "$*")"
  queue_changed
  echo "$to $id" >&2
}

# human_words <quote> <since>: the human's own entries in this session's transcript newer than <since>
# whose words contain <quote>, one JSON line each (`agent-panel human`: a typed prompt or a dialog
# answer, never a paste or what the fleet typed), or what is missing (stderr, rc 1). The transcript
# is the harness's record, so an agent's own "the human said yes" proves nothing. The quote is 3+
# characters unless it is the whole entry, so a stray "a" cannot stand for a message. A dispatched
# session has no human at it. relay_proof and `said` (agent-hold set --by human) both check through it.
human_words() {
  local quote="$1" since="$2" sid t said hits
  caller_is human || { echo "the caller is a $(caller_kind) (agent-panel caller), and a dispatched session or a machine has no human at it" >&2; return 1; }
  sid="$(caller_session)"
  [ -n "$sid" ] || { echo "no Claude session above this process to find the transcript by" >&2; return 1; }
  t="$(session_transcript "$sid")"
  [ -n "$t" ] || { echo "no transcript for session $sid" >&2; return 1; }
  command -v agent-panel >/dev/null 2>&1 || { echo "agent-panel is not installed" >&2; return 1; }
  said="$(agent-panel human "$t" --since "$since")" || { echo "agent-panel human failed on $t" >&2; return 1; }
  hits="$(jq -c -s --arg q "$quote" '
    def n: ascii_downcase | gsub("\\s+"; " ") | sub("^ "; "") | sub(" $"; "");
    ($q | n) as $qn | ($qn | length) as $ql
    | .[] | select(((.text | n) | contains($qn)) and ($ql >= 3 or (.text | n) == $qn))' <<<"$said" 2>/dev/null)"
  [ -n "$hits" ] || { echo "no words of the human's in this session since $since contain: $quote" >&2; return 1; }
  printf '%s\n' "$hits"
}

# quote_picks <ask file> <options> <option> <quote>: true when the human's words pick <option>: they
# name it, or they and its `option_notes` meaning hold one another (either may be the longer, a
# fragment of 8+ characters), and they name no other option. Prints why on failure: rc 1 when they
# name another option, rc 2 when they name none and leave the pick to the session's reading.
quote_picks() {
  local f="$1" opts="$2" opt="$3" q="$4" names i note ql
  names="$(named_options "$opts" "$q")"
  if [ -n "$names" ]; then
    [ "$names" = "$opt" ] && return 0
    echo "they name $(paste -sd, <<<"$names" | sed 's/,/ and /g'), not $opt"; return 1
  fi
  local os=() ns=()
  IFS='|' read -r -a os <<< "$opts"; IFS='|' read -r -a ns <<< "$(field "$f" option_notes)"
  ql="$(oneline "${q,,}")"
  for i in "${!os[@]}"; do
    [ "${os[i]}" = "$opt" ] || continue
    note="$(oneline "${ns[i]:-}")"; note="${note,,}"
    [ -n "$note" ] && { [[ "$ql" == *"$note"* ]] || { [ "${#ql}" -ge 8 ] && [[ "$note" == *"$ql"* ]]; }; } && return 0
  done
  echo "they name no option and do not match $opt's note"; return 2
}

# relay_proof <id> <quote> <answer>: why an attended session may record the human's answer to <id>, or
# what is missing (stderr, rc 1). The quote passes human_words since the ask was posted, so a go typed
# before the ask was shown counts; only an ask at the human floor also needs its id in that entry's
# words or in what they were shown. The answer is one of the ask's options when it has any, and the
# words do not contradict it: neither the quote nor the human's entry names another option ("don't
# keep them, drop them" does not pick keep). An entry that answers several asks a line each is read by
# the lines naming this ask's id, or whole when those lines name no option (2026-12-07: "jP2iY3 drop"
# on its own line refused "2cwwjk return").
# Words that name no option ("yes, go off your recs") are the human answering in the session, and the
# session reads which option they mean, because an attended session answers from the conversation;
# RELAY_NOTE then says so for the answer note. Only a pending ask, or one the judge or a hold answered,
# takes it.
relay_proof() {
  local id="$1" quote="$2" answer="$3" f made hits why rc; RELAY_NOTE=""
  f="$(ask_file "$id")"; [ -n "$f" ] || { echo "no ask '$id'" >&2; return 1; }
  id="$(field "$f" id)"; made="$(now_utc "$(field "$f" created)" 2>/dev/null)"
  [ -n "$made" ] || { echo "ask $id has no created time to look after" >&2; return 1; }
  [ -n "$answer" ] || { echo "no answer given, only the words" >&2; return 1; }
  case "$(field "$f" status):$(field "$f" answered_by)" in
    pending:*|answered:judge|answered:hold) ;;
    *) echo "ask $id is $(field "$f" status), not waiting on the human" >&2; return 1 ;;
  esac
  local opts picked reading=""; opts="$(field "$f" options)"
  if [ -n "$opts" ]; then
    picked="$(named_option "$opts" "$answer")"
    [ -n "$picked" ] || { echo "the answer '$answer' names none (or more than one) of ask $id's options: $opts" >&2; return 1; }
    why="$(quote_picks "$f" "$opts" "$picked" "$quote")"; rc=$?
    case "$rc" in
      0) ;; 2) reading=1 ;;
      *) echo "the quote '$quote' does not pick '$picked': $why" >&2; return 1 ;;
    esac
  fi
  hits="$(human_words "$quote" "$made")" || return 1
  if [ -n "$opts" ]; then
    local t w
    while IFS=$'\t' read -r t w; do
      why="$(quote_picks "$f" "$opts" "$picked" "$t")"; rc=$?
      # Lines naming the id that name no option ("<id>:" then "keep" below it) are read as the whole entry.
      [ "$rc" != 2 ] || [ "$t" = "$w" ] || { why="$(quote_picks "$f" "$opts" "$picked" "$w")"; rc=$?; }
      [ "$rc" = 0 ] && reading=""
      [ "$rc" = 1 ] || continue
      echo "the human's whole message does not pick '$picked': $why" >&2; return 1
    done < <(jq -r --arg id "$id" 'def n: gsub("\\s+"; " "); .text | (split("\n") | map(select(ascii_downcase | contains($id | ascii_downcase)))) as $l
      | [(if ($l | length) > 0 then ($l | join(" ")) else . end | n), (n)] | @tsv' <<<"$hits")
  fi
  # Only an ask at the human floor needs its id in what the human was shown or typed: an "okay, do it"
  # given before the session showed it is no yes to a decision the human reserved.
  if human_floor "$(field "$f" question) $(field "$f" options)" "$f" "$answer" >/dev/null; then
    jq -e -s --arg id "$id" '
      def n: ascii_downcase | gsub("\\s+"; " ") | sub("^ "; "") | sub(" $"; "");
      any(.[]; ((.shown // "" | n) | contains($id | n)) or ((.text | n) | contains($id | n)))' <<<"$hits" >/dev/null 2>&1 ||
      { echo "ask $id is at the human floor: its id is in neither what the human was shown nor their words, so show it and take their yes" >&2; return 1; }
  fi
  [ -z "$reading" ] || RELAY_NOTE="the session's reading of their words as '$picked': "
  return 0
}

# cmd_said --since <time> <words...>: exit 0 when the human typed those words in this attended
# session since <time> (human_words), else say what is missing and exit 1. A command that takes the
# human's word for something no ask carries (agent-hold set --by human) checks the quote here.
cmd_said() {
  local since=""
  [ "${1:-}" = --since ] && { since="${2:-}"; shift 2 2>/dev/null || shift $#; }
  local quote; quote="$(oneline "$*")"
  [ -n "$since" ] && [ -n "$quote" ] || { echo "usage: agent-ask said --since <time> <the human's words>" >&2; return 2; }
  since="$(now_utc "$since" 2>/dev/null)" || { echo "agent-ask said: --since does not read as a time" >&2; return 2; }
  human_words "$quote" "$since" >/dev/null
}

# cmd_answer_cli [--by who] [--quote words] <id> <answer...>: the `answer` subcommand. `human` needs
# the human's own channel (a board, or the reply typed into the session). Called from inside an
# agent session (caller_in_session: a claude ancestor or a queue item) the answer is the agent's: `agent`
# is the default, and `human` is accepted only as a relay with proof: `--by human --quote` from an
# attended session passes relay_proof, and the ask records the human, `relayed_by` the session and
# their words in `answer_note`. `judge` and `shepherd` are never allowed (the judge and the sweeps
# call cmd_answer directly), and a dispatched session never relays. 2026-11-20 ask 5ZRfWB read
# answered_by human with no human answer; a bare `--by human` is still refused, so an agent's own
# claim proves nothing. The boards run outside a session, which the derived caller sees, so none strips an environment.
cmd_answer_cli() {
  local by=human in_agent="" quote="" quoted=""
  ! caller_in_session || in_agent=1
  # Only the human's own hand answers as the human: a terminal, a board or the hub (kind human, no session). A session, a
  # machine or a caller of unknown kind answers as the agent, whatever its environment says.
  { caller_is human && [ -z "$in_agent" ]; } || by=agent
  while [ "${1:-}" = --by ] || [ "${1:-}" = --quote ]; do
    case "$1" in --by) by="${2:-}" ;; --quote) quote="$(oneline "${2:-}")"; quoted=1 ;; esac
    shift 2 2>/dev/null || shift $#
  done
  case "$by" in human|judge|shepherd|agent) ;; *) echo "agent-ask: --by is human, judge, shepherd or agent" >&2; return 2 ;; esac
  if [ -z "$in_agent" ] && [ "$by" = human ] && ! caller_is human; then
    echo "agent-ask: only the human's own hand answers as human, and this caller is a $(caller_kind) (agent-panel caller)" >&2; return 2
  fi
  if [ -n "$quoted" ] && { [ "$by" != human ] || [ -z "$in_agent" ] || [ -z "$quote" ]; }; then
    echo "agent-ask: --quote is the words of the human an attended session relays, with --by human, from inside a session" >&2; return 2
  fi
  if [ -n "$in_agent" ] && [ "$by" != agent ]; then
    if [ "$by" = human ] && [ -n "$quote" ]; then
      # The proof first, the fields only once the answer is recorded: a refused answer leaves
      # no "relayed" note on a pending ask.
      local f id="${1:-}"; shift 2>/dev/null || true
      relay_proof "$id" "$quote" "$(oneline "$*")" || { echo "agent-ask: cannot record this as the human's answer (why: above)" >&2; return 1; }
      f="$(ask_file "$id")"
      # An option that sets a who: human key is the human's own pick: a relay would close it with nothing applied.
      local opt; opt="$(named_option "$(field "$f" options)" "$(oneline "$*")")"
      if [ -n "$opt" ] && session_sets "$f" "$opt" >&2; then return 1; fi
      cmd_answer --by human "$id" "$@" || return $?
      fm_set "$f" relayed_by "$(caller_session)" answer_note "relayed in session $(caller_session): $RELAY_NOTE$(cut -c1-300 <<<"$quote")"
      return 0
    else
      echo "agent-ask: an agent session answers as agent, not $by; the human answers from a board or in the session, and an attended session relays their words with --by human --quote '<their words>'" >&2; return 2
    fi
  fi
  if [ "$by" = human ]; then answer_setting "$@" || return; fi
  cmd_answer --by "$by" "$@"
}

# answer_setting <id> <answer...>: the human's own answer (agent-web, a board, their terminal) to an ask
# that carries `set:` applies the setting of the option it names, before the answer is recorded, so a
# refused set leaves the ask pending and says why. Run by agent-web's audited route (AGENT_AUDITED is
# this process's parent, settings' actor test), settings runs as agent-web, with this shell's pid
# passed on as its parent's; else as hand. The row's by names the ask. An answer that names no option,
# or an option that sets nothing, sets nothing. Only a pending ask applies one: a second click or a
# stale page on an ask already answered or closed is refused, so no setting moves on a settled question.
answer_setting() {
  local id="${1:-}" f opt kv st; shift
  f="$(ask_file "$id")"; [ -n "$f" ] && [ -n "$(field "$f" set)" ] || return 0
  opt="$(named_option "$(field "$f" options)" "$(oneline "$*")")"
  [ -n "$opt" ] && kv="$(ask_set_of "$f" "$opt")" && [ -n "$kv" ] || return 0
  st="$(field "$f" status)"
  [ "$st" = pending ] || { echo "agent-ask: $id is $st already, so its option $opt does not set ${kv%%=*} now; run 'settings set ${kv%%=*} ${kv#*=}' to change it" >&2; return 1; }
  local run=("$AGENT_ASK_SETTINGS_CMD" set "${kv%%=*}" "${kv#*=}" --ask "$(field "$f" id)")
  if [ "${AGENT_AUDITED:-}" = "$PPID" ]; then AGENT_AUDITED=$BASHPID "${run[@]}" >&2
  else "${run[@]}" >&2; fi && return 0
  echo "agent-ask: $id is still pending: its option $opt sets ${kv%%=*} to ${kv#*=}, and settings refused that (above)" >&2
  return 1
}

# session_sets <file> <option>: exit 0, and tell the session (stdout, which ask-settle.sh hands it),
# when the option the human picked in chat, or a session relays, sets a who: human key: the session cannot apply it (the
# settings-who-human rule), so the ask stays pending for their pick on agent-web or their own
# `settings set`, and is not closed as answered with nothing applied.
session_sets() {
  local kv; kv="$(ask_set_of "$1" "$2")"
  [ -n "$kv" ] || return 1
  echo "agent-ask: ask $(field "$1" id) stays pending: its option $2 sets ${kv%%=*} to ${kv#*=}, which only the human applies. Tell them to pick $2 on agent-web, or run 'settings set ${kv%%=*} ${kv#*=}' in their terminal."
}

cmd_answer() {
  local by=human
  if [ "${1:-}" = --by ]; then by="${2:-}"; shift 2 2>/dev/null || shift $#; fi
  case "$by" in human|judge|shepherd|agent) ;; *) echo "agent-ask: --by is human, judge, shepherd or agent" >&2; return 2 ;; esac
  local id="${1:-}"; shift 2>/dev/null || true
  local answer; answer="$(oneline "$*")"
  [ -n "$id" ] && [ -n "$answer" ] || { echo "usage: agent-ask answer [--by human|judge|shepherd|agent] [--quote words] <id> <answer...>" >&2; return 2; }
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  local of; of="$(field "$f" audit_of)"
  if [ -n "$of" ]; then audit_answer "$f" "$of" "$answer" "$by"; return; fi
  if [ "$by" = agent ] && [ "$(field "$f" status)" != pending ]; then
    echo "agent-ask: $id is $(field "$f" status); an agent answer does not replace one" >&2; return 1
  fi
  # An agent answers what the judge would not send to the human; its answer releases what the ask
  # holds, as the judge's does. What takes only the human's is agent_refused's.
  if [ "$by" = agent ]; then
    local mine
    if mine="$(agent_refused "$f" "$answer")"; then
      echo "agent-ask: $id needs the human ($mine); it stays pending for them (agent-ask recommend $id <option> sets your pick; if what it asks for is done already, agent-ask check $id '<command that exits 0 once it is>' answers it on that proof)" >&2
      return 1
    fi
  fi

  # A human answer is the review of any judge answer. One given after the judge's stands beside
  # it: the judge's stays what judge-eval and the precedents read, so the override is what counts.
  local beside=""
  if [ "$by" = human ]; then
    review_judge_answer "$f" "$answer" "from a board"
    case "$(field "$f" answered_by)" in judge|hold) beside=1 ;; esac
  fi
  # The answer is recorded now and delivered in the background (cmd_deliver), so a board returns
  # at once. A beside answer while the judge's own delivery still waits sends that one first: it
  # is the one that resumes the session, and a beside answer resumes nothing.
  if [ -n "$beside" ]; then
    [ "$(field "$f" delivery)" != queued ] || cmd_deliver "$id"
    fm_set "$f" delivery queued delivery_at "$(now_iso)" delivery_answer "$answer"
    queue_changed
  else
    record_answer "$f" "$by" "$answer" delivery queued delivery_at "$(now_iso)" || return 1
  fi
  delivery_changed

  # No page: only the human answers, so "ask answered" told them what they just did. The
  # producer learns from the file (post --wait), deliver_to_session, and ask-resume.
  echo "answered $id: $answer" >&2
}

# agent_refused <ask file> [<answer>]: why only the human may give this ask that answer, worded to follow
# "needs the human (", or fail when an agent may: an approval, an ask the judge marked human-only or sent
# to the human (`judge: human`, unless its rule is `grounded`: answerable, with no option to take, or
# it held only the answer in `judge_held_answer`), and one at the human floor (human_floor: the
# judge's own reach, or an answer that drops the human's work). An agent answers the rest: an
# ask the judge would answer itself, or one not judged yet or whose call failed. The one list of
# who may not answer: `answer` refuses by it and `return` reopens by it. Why (ar-5156): MVGdCe, a
# look approval the judge sent to the human, was answered "merge" by an agent; the asking session
# rightly refused it, and fleet-sessions read it as STALLED, its only ask answered.
agent_refused() {
  local f="$1" why
  if [ "$(field "$f" kind)" = approval ]; then echo "it is an approval"
  # gate: aa-human-only
  elif [ "$(field "$f" judge_human_only)" = true ]; then echo "the judge marked it human-only"
  # A verdict held only for the answer it would give (judge_held_answer) leaves other answers to human_floor.
  elif [ "$(field "$f" judge)" = human ] && [ "$(field "$f" judge_rule)" != grounded ] && [ -z "$(field "$f" judge_held_answer)" ]; then
    why="$(field "$f" judge_reason)"; echo "the judge sent it to the human${why:+: ${why%.}}"
  elif why="$(human_floor "$(field "$f" question) $(field "$f" options)" "$f" "${2:-}")"; then echo "it ${why%$'\n'}"
  elif why="$(ask_sets_words "$f")"; then echo "it ${why%$'\n'}"
  else return 1; fi
}

# cmd_return [--dry-run] (--refused | <id>...): an agent's answer to an ask only the human answers
# (agent_refused) goes back to pending, for the human. The agent's answer is kept as `agent_answer`,
# never as `recommend`, which the judge could take and so answer it again. The answer, delivery and
# `resumed_at` fields go in the same rewrite, so the human's answer is recorded, delivered and
# resumed as on any pending ask; a queue item held on the ask that has not started is held again
# (agent-queue ask_pending reads the status), one already running carries on. An ask whose delivery
# is still queued or running is left until it is done. --refused takes every such ask (answers given
# before a refusal existed, ar-5156); a named id must be one. Prints `<project> TAB <id> TAB <why>`
# per ask, and --dry-run writes nothing.
cmd_return() {
  local dry="" all="" a f id why tmp rc=0 ids=() files=(); local -A seen=()
  for a in "$@"; do
    case "$a" in
      --dry-run) dry=1 ;; --refused) all=1 ;;
      -*) echo "usage: agent-ask return [--dry-run] (--refused | <id>...)" >&2; return 2 ;;
      *) ids+=("$a") ;;
    esac
  done
  [ -n "$all" ] || [ ${#ids[@]} -gt 0 ] || { echo "usage: agent-ask return [--dry-run] (--refused | <id>...)" >&2; return 2; }
  if [ -n "$all" ]; then
    mapfile -t files < <(ask_files --all | xargs -r -d '\n' grep -lx 'answered_by: agent' 2>/dev/null)
  fi
  for id in "${ids[@]}"; do
    f="$(ask_file "$id")"
    [ -n "$f" ] && files+=("$f") || { echo "agent-ask: no ask '$id'" >&2; rc=1; }
  done
  for f in "${files[@]}"; do
    [ -z "${seen[$f]:-}" ] || continue; seen[$f]=1
    id="$(field "$f" id)"
    if [ "$(field "$f" status):$(field "$f" answered_by)" != answered:agent ]; then
      [ -n "$all" ] || { echo "agent-ask: $id is not an agent's answer ($(field "$f" status), by $(field "$f" answered_by))" >&2; rc=1; }
      continue
    fi
    if ! why="$(agent_refused "$f" "$(field "$f" answer)")"; then
      [ -n "$all" ] || { echo "agent-ask: $id takes an agent's answer, so it stays answered" >&2; rc=1; }
      continue
    fi
    case "$(field "$f" delivery)" in queued|delivering)
      echo "agent-ask: $id's answer is still being delivered; return it once that is done" >&2; rc=1; continue ;;
    esac
    if [ -n "$dry" ]; then printf '%s\t%s\t%s\n' "$(field "$f" project)" "$id" "$why"; continue; fi
    # One rename: the copy takes both rewrites, so no reader sees a pending ask that still has its answer.
    if (
      command -v flock >/dev/null 2>&1 && flock 9
      [ "$(field "$f" status):$(field "$f" answered_by)" = answered:agent ] || exit 1
      case "$(field "$f" delivery)" in queued|delivering) exit 1 ;; esac
      tmp="$(mktemp "$f.XXXXXX")" && cp "$f" "$tmp" &&
        FM_LOCKED=1 fm_set "$tmp" status pending agent_answer "$(field "$f" answer)" \
          agent_answered_at "$(field "$f" answered_at)" returned_at "$(now_iso)" &&
        drop_lines "$tmp" answer answered_at answered_by resumed_at delivery delivery_at delivery_note delivery_answer &&
        mv "$tmp" "$f" || { rm -f "$tmp"; exit 1; }
    ) 9>"$(dirname "$f")/.lock"; then
      printf '%s\t%s\t%s\n' "$(field "$f" project)" "$id" "$why"
    else echo "agent-ask: $id changed while it was returned; left as it is" >&2; rc=1; fi
  done
  [ -n "$dry" ] || queue_changed
  return "$rc"
}

# record_answer <file> <by> <answer> [<key> <value>...]: the ask's answer fields, and any others
# given (cmd_answer's delivery claim), in one locked rewrite, so no reader sees `status: answered`
# ahead of its answer, and the boards told. The judge answers a pending ask only: it fails,
# writing nothing, when the human or a cancel got there during its model call; so does a hold's.
record_answer() {
  local f="$1" by="$2" answer="$3"; shift 3
  (
    command -v flock >/dev/null 2>&1 && flock 9
    case "$by" in
      judge|agent) [ "$(field "$f" status)" = pending ] || exit 1 ;;
      # A hold answers only the routed ask it stands for, once (cmd_released).
      hold) is_routed "$f" || exit 1 ;;
    esac
    FM_LOCKED=1 fm_set "$f" status answered answer "$answer" answered_at "$(now_iso)" answered_by "$by" "$@"
  ) 9>"$(dirname "$f")/.lock" || return 1
  queue_changed
}

# cmd_released <id> <hold>: the human did the action a routed ask stood for (route_physical) and
# released its hold, which carried the ask (agent-hold set --ask): the ask is answered `done` by
# hold and delivered as any answer is, typed into each live session on it and its resume run (a
# `reopen` restarts the sessions that closed over it). Once only: record_answer takes a cancelled
# routed ask, and the answer makes it answered. Refused unless agent-hold reads the hold free.
cmd_released() {
  local id="${1:-}" hold="${2:-}" f
  [ -n "$id" ] && [ -n "$hold" ] || { echo "usage: agent-ask released <id> <hold>" >&2; return 2; }
  f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  [ "$(field "$f" routed_hold)" = "$hold" ] || { echo "agent-ask: $id was not routed to hold $hold" >&2; return 1; }
  hold_free "$hold" || { echo "agent-ask: hold $hold still stands (or could not be read); agent-hold release $hold answers $id" >&2; return 1; }
  record_answer "$f" hold done answer_note "hold $hold released: the action is done" \
      delivery queued delivery_at "$(now_iso)" ||
    { echo "agent-ask: $id is $(field "$f" status), not a routed ask waiting on its hold" >&2; return 1; }
  delivery_changed
  echo "answered $id: done (hold $hold released)" >&2
}

# audit_answer <audit file> <id of the ask it audits> <answer> <by>: the audit's answer is the
# review of that live answer, and nothing else: no session, board row or resume of its own. The
# judge's option records `kept`; another records the override (the demote check runs) and goes to
# the asker as the human's answer beside the judge's (cmd_answer). Only the human reviews, and an
# answer naming no option scores nothing.
audit_answer() {
  local f="$1" of="$2" answer="$3" by="$4" g before after
  record_answer "$f" "$by" "$answer" || return 1
  echo "answered $(field "$f" id): $answer" >&2
  [ "$by" = human ] || return 0
  g="$(ask_file "$of")"
  [ -n "$g" ] || { echo "agent-ask: ask $of, which this audits, is gone; nothing reviewed" >&2; return 0; }
  before="$(field "$g" judge_override)"
  [ -n "$(named_option "$(field "$g" options)" "$answer")" ] ||
    echo "agent-ask: '$answer' names no option of ask $of, so the audit reviewed nothing; answer it with one of them" >&2
  review_judge_answer "$g" "$answer" audit
  after="$(field "$g" judge_override)"
  case "$after" in "$before"|kept|none) ;; *) cmd_answer "$of" "$after" ;; esac
}

# not_an_answer <message>: true when a message to the session cannot answer a free-text ask: a
# slash command (/name, not a path), a message ending in ?, or one opening with a question word.
# A hedged answer ending in ? is cancelled too: the session asks again, which costs less than
# a question recorded as an answer. Words alone cannot tell a reply from a new topic.
not_an_answer() {
  local m="${1,,}"
  local lead='^(why|what|whats|what.s|how many|how much|were you|are you|did you|do you|can you|could you|is it|is there)([[:space:]]|$)'
  local cmd='^/[a-z][a-z0-9:_-]*([[:space:]]|$)'
  m="${m#"${m%%[![:space:]]*}"}"
  [[ "$m" =~ $cmd || "$m" == *"?" || "$m" =~ $lead ]]
}

bare_yes() {
  [[ "$1" != *"?"* ]] && words_only "$1" "$AGENT_ASK_YES_WORDS" "$AGENT_ASK_YES_FILLER"
}

# words_only <text> <must> <may>: true when every word of <text> is one of <must> or <may>, and,
# when <must> is not empty, one is of <must>. Case, apostrophes and punctuation are ignored. A word
# of 4+ letters also matches a listed word of 3+ with its first letter and the same letters or one
# letter more or fewer (bare_yes: "suer thansk"). An empty text with an empty <must> is true.
words_only() {
  WORDS_ONLY_MSG="$1" awk -v must="$2" -v may="$3" '
    function srt(s,   n, i, j, c, t) {
      n = length(s); for (i = 1; i <= n; i++) c[i] = substr(s, i, 1)
      for (i = 2; i <= n; i++) { t = c[i]; for (j = i - 1; j >= 1 && c[j] > t; j--) c[j + 1] = c[j]; c[j + 1] = t }
      t = ""; for (i = 1; i <= n; i++) t = t c[i]; return t
    }
    # one letter more: the sorted shorter is the sorted longer with one letter left out
    function plus1(l, s,   i) {
      for (i = 1; i <= length(l); i++) if (substr(l, 1, i - 1) substr(l, i + 1) == s) return 1
      return 0
    }
    function near(t, w,   a, b) {
      if (t == w) return 1
      if (length(t) < 4 || length(w) < 3 || substr(t, 1, 1) != substr(w, 1, 1)) return 0
      a = srt(t); b = srt(w)
      return a == b || (length(a) == length(b) + 1 && plus1(a, b)) || (length(b) == length(a) + 1 && plus1(b, a))
    }
    function inlist(t, list,   n, w, i) {
      n = split(list, w, " "); for (i = 1; i <= n; i++) if (near(t, w[i])) return 1
      return 0
    }
    BEGIN {
      m = tolower(ENVIRON["WORDS_ONLY_MSG"]); gsub(/\047/, "", m); gsub(/[[:space:][:punct:]]+/, " ", m)
      n = split(m, tok, " "); hit = (must == "")
      for (i = 1; i <= n; i++) {
        if (inlist(tok[i], must)) hit = 1
        else if (!inlist(tok[i], may)) exit 1
      }
      exit !hit
    }'
}

# agrees <message>: true when a reply agrees with a recommendation: the whole message is a bare yes
# (bare_yes), or it ends in a yes phrase: from some clause on to the end, two or more words that
# are a bare yes ("why ask me, do it", "already landed. go ahead, thanks"). A clause starts after
# . , ; : ! or a line break. A reply holding a "?" or a veto word (AGENT_ASK_YES_VETO) never
# agrees: a question may be a real one ("what does the drain delete? go ahead"), and "do it, but
# only after the PR merges" is not a yes. One word alone is not a phrase, so "ok, added the
# login" and "yes, i have two ryzen 9s" agree with nothing. The veto reads the whole reply, so
# "no problem, go ahead" cancels as it did before: it errs toward recording nothing. 2026-11-30:
# "why ask me, do it" missed the bare yes, its ask closed unanswered, and the session asked the
# same drop again (ar-7267).
agrees() {
  bare_yes "$1" && return 0
  [[ "$1" != *"?"* ]] || return 1
  local m="${1,,}" w rest words=() clause=$'[.,;:!\n](.*)$'
  m="${m//\'/}"
  for w in $AGENT_ASK_YES_VETO; do
    [[ " ${m//[^[:alnum:]]/ } " == *" $w "* ]] && return 1
  done
  rest="$m"
  while [[ "$rest" =~ $clause ]]; do
    rest="${BASH_REMATCH[1]}"
    read -ra words <<<"${rest//[^[:alnum:]]/ }"
    [ "${#words[@]}" -ge 2 ] && bare_yes "$rest" && return 0
  done
  return 1
}

# picked_option <options> <message>: the one option a message to the session picks; nothing when it
# picks none. A pick is a reply, not a mention. A message holding a "?" or reading as a question or
# a slash command (not_an_answer) picks nothing. Inside a clause (split at a ( or ), at . , ; : !
# before a space, or at a line break, so an option such as 0.5.3 stays whole) an option picks only
# when it leads the clause: every word before it is an approval, filler or pick word (words_only;
# AGENT_ASK_PICK_WORDS), so "ok b", "i think b" and "no, wait for the row" pick, and "still many
# rows" only names rows. When the message names no option, a clause that is a card number with only
# such words around it ("2", "option 2") picks that option, 1 the first. Clauses that pick two
# different options pick none. 2026-12-06: "ok waht happenenig? still many rows.. seesm liike queu
# eis low?" was recorded as option `rows` of the decision sheet ZxtnXD (ar-7791).
picked_option() {
  local m="${2,,}" t clause pick n at c rest opts=() picks=() any nl=$'\n'
  local lead="$AGENT_ASK_YES_WORDS $AGENT_ASK_YES_FILLER $AGENT_ASK_PICK_WORDS"
  [[ "$m" != *"?"* ]] && ! not_an_answer "$m" || return 0
  IFS='|' read -ra opts <<< "$1"
  t="${m#"${m%%[![:space:]]*}"}"; t="${t%"${t##*[![:space:]]}"}"
  while [[ "$t" == *[.!] ]]; do t="${t%[.!]}"; done
  for pick in "${opts[@]}"; do
    [ -n "$pick" ] && [ "${pick,,}" = "$t" ] && { printf '%s' "$pick"; return 0; }
  done
  named_options_into "$1" "$m"; any="${#NAMED_OPTIONS[@]}"
  t="${m//[()]/$nl}"; t="${t//$'\t'/ }"
  for c in . , ';' : '!'; do t="${t//"$c "/$nl}"; done
  while IFS= read -r clause; do
    named_options_into "$1" "$clause"
    if [ "${#NAMED_OPTIONS[@]}" -eq 1 ]; then
      pick="${NAMED_OPTIONS[0]}"
      word_in "${pick,,}" "$clause" at && words_only "${clause:0:at}" "" "$lead" && picks+=("$pick")
    elif [ "$any" -eq 0 ] && [ "${#NAMED_OPTIONS[@]}" -eq 0 ] &&
         [[ "$clause" =~ (^|[^[:alnum:]])([0-9]{1,2})([^[:alnum:].]|$) ]]; then
      # The words around the matched number, cut at its own position.
      rest="${clause%%"${BASH_REMATCH[0]}"*}${BASH_REMATCH[1]} ${BASH_REMATCH[3]}${clause#*"${BASH_REMATCH[0]}"}"
      n=$((10#${BASH_REMATCH[2]}))
      [ "$n" -ge 1 ] && [ "$n" -le "${#opts[@]}" ] && words_only "$rest" "" "$lead" && picks+=("${opts[n-1]}")
    fi
  done <<< "$t"
  [ "${#picks[@]}" -gt 0 ] || return 0
  for pick in "${picks[@]}"; do [ "$pick" = "${picks[0]}" ] || return 0; done
  printf '%s' "${picks[0]}"
}

# settle-session <claude_session> answered [text...]: the human typed into the session (the
# UserPromptSubmit hook), so every pending ask it owns leaves the human's list: the conversation
# now holds the question. A message picking an option (picked_option) answers with it; one that
# names exactly one option without picking it leaves the ask pending and tells the session, which
# answers the human in chat and relays a pick it reads there (`answer --by human --quote`); an ask
# with no options takes the message as its answer unless it is a question or a slash command
# (not_an_answer); a reply that agrees (agrees: a bare yes, or a yes phrase with no veto word) and
# names no option, to the session's only pending ask, one with a recommend and no other session on
# it, answers the recommend; any other message cancels it, recording no answer, and prints one
# line per ask cancelled (ask-settle.sh returns it to the session as context) telling the session
# to answer the human in chat and post again only when a later step changes the question: the
# old "ask again" line had sessions re-post the same drop three times (ar-7267). 2026-11-03 "were you going to post
# which ones i could close out" was recorded as the answer to a free-text ask about a runner pool.
# 2026-11-04 any message answered every ask, so "whats going on here?" closed three go|later
# cleanup asks as answered; then from #876 such a message left the ask pending, so a reply like
# "I already clicked that" kept a session on every board after the human had answered it
# (2026-11-06). An ask a queue item waits on (queue_waits) is not cancelled: it stays pending
# for the human. A prompt the fleet typed (fleet_typed: a board's "Answer to ask <id>: ...", the
# shepherd's /wind-down, a restore, a dispatch brief, a park or wake resume) is not the human
# typing, so every ask stays as it was: on 2026-11-16 a /wind-down cancelled an ask unseen. Nor is
# a notice the harness submits as a prompt (harness_text: a task notification, a peer's message,
# another session's idle or delivery notice): on 2026-11-18 idle notices cancelled JC28Rf and
# PaIYoy as naming none of their options. With no table to tell, it settles nothing and fails,
# the side that loses no ask.
cmd_settle_session() {
  local owner="${1:-}" to="${2:-}"; shift 2 2>/dev/null || shift $#
  [ -n "$owner" ] && [ "$to" = answered ] ||
    { echo "usage: agent-ask settle-session <claude_session> answered [text...]" >&2; return 2; }
  harness_text "$*" && return 0
  [ $? -eq 1 ] || return 1
  fleet_typed "$*" && return 0
  [ $? -eq 1 ] || return 1
  local full text f opts pick yes=""; full="$(oneline "$*")"; text="$(cut -c1-200 <<<"$full")"
  # A yes answers only the one question on screen: the session's only pending ask. agrees reads
  # the raw text, whose lines are clauses.
  if agrees "$*" && [ "$(ask_files --all | xargs -r -d '\n' grep -lxF "claude_session: $owner" |
        ask_open_files | wc -l)" -eq 1 ]; then yes=1; fi
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    grep -qxF "claude_session: $owner" "$f" || continue
    review_judge_answer "$f" "$text" "in session"
    [ "$(field "$f" status)" = pending ] || continue
    opts="$(field "$f" options)"; pick=""
    [ -z "$opts" ] || pick="$(picked_option "$opts" "$*")" || pick=""
    if [ -n "$pick" ]; then
      ! session_sets "$f" "$pick" || continue
      fm_set "$f" answer_note "in session: $text"
      record_answer "$f" human "$pick"
    elif is_parked "$f"; then
      # Parked: only a picked option settles it; other talk in the session leaves it until its date.
      continue
    elif [ -n "$yes" ] && [ -n "$opts" ] && pick="$(field "$f" recommend)" && [ -n "$pick" ] &&
         [ "$(ask_sessions "$f" | wc -l)" -eq 1 ] && [ -z "$(named_options "$opts" "$full")" ]; then
      # "yes" to a card that marks a recommendation takes it (agrees), unless other sessions
      # share the ask or the reply names two options; a cancel here left a drain the human
      # approved waiting 12 hours (2026-11-18, ar-3091).
      ! session_sets "$f" "$pick" || continue
      fm_set "$f" answer_note "in session: $text (a yes: the recommendation)"
      record_answer "$f" human "$pick"
    elif [ -z "$opts" ] && ! not_an_answer "$full"; then
      fm_set "$f" answer_note "in session: $text"
      record_answer "$f" human "in session: ${text:-(no text)}"
    elif queue_waits "$(field "$f" id)"; then
      continue
    elif [ "$(ask_sessions "$f" | wc -l)" -gt 1 ]; then
      # A shared blocker ask: other sessions still wait on it, so the reply only takes this one off.
      detach_session "$f" "$owner"
      echo "agent-ask: this session no longer waits on blocker ask $(field "$f" id) (\"$(field "$f" question | cut -c1-120)\"); it stays pending for the other sessions on it. Answer the human's message in chat; post it again with the same --blocker only when a later step changes what you need."
    elif [ -n "$opts" ] && pick="$(named_option "$opts" "$full")" && [ -n "$pick" ]; then
      # A mention is no pick, and no cancel either: the message is about the ask, so it stays for
      # the session to settle with the human in chat.
      echo "agent-ask: ask $(field "$f" id) (\"$(field "$f" question | cut -c1-120)\") stays pending: the message just sent names its option '$pick' but does not pick it (a question, or the word inside a sentence about something else). Answer the human in chat; if they pick an option there, relay it with: agent-ask answer --by human --quote '<their words>' $(field "$f" id) <option>"
    else
      # stdout is what ask-settle.sh hands the session: without it the session keeps saying "this
      # is still ask X" and waits on the human (2026-11-17, ask qAlEej, hub %75).
      close_ask cancelled "$(field "$f" id)" "replied in session: ${text:-(no text)}" 2>/dev/null
      local why="is not an answer to it"
      [ -z "$opts" ] || why="names none of its options"
      echo "agent-ask: ask $(field "$f" id) (\"$(field "$f" question | cut -c1-120)\") was cancelled: the message just sent $why, so nothing waits on it. Answer the human's message in chat and do not say the ask is still pending; post a new ask only when a later step changes the question, never the same one again. If your reply ends on a question for the human, file that question (88-ask-filed), not this one."
    fi
  done < <(ask_files --all)
  return 0
}

# review_judge_answer <file> <text> <where>: a human message read as the review of what the judge
# answered, or is waiting to assume, on this ask. <where> is "in session" or "from a board". Picking
# one other option (picked_option: a mention is no pick) records judge_override (the label
# judge-eval scores) and runs the demote check. Picking the judge's own records `kept`, the only review judge-eval scores as agreement. On a
# pending ask, a message naming no option changes nothing: the answer stays armed until the human
# answers that ask (a message about other work is no answer to it).
#
# After an answer at post, the first message in the session naming no option closes the review
# with `none`, which is silence, not agreement, so later ones about other things cannot read as an
# override. After an assumed answer the human may not have seen the question yet, so a later pick
# still counts; so does a board answer on any judge answer, which names its ask. Free text naming no option is never guessed at.
review_judge_answer() {
  local f="$1" text="$2" where="$3" said pick pending=""
  load_ask "$f"
  if [ "${ASK[answered_by]:-}" = judge ]; then
    said="${ASK[answer]:-}"
    case "${ASK[judge_override]:-}" in
      "") ;;
      none) [ "$where" != "in session" ] || [ -n "${ASK[assume_at]:-}" ] || return 0 ;;
      *) return 0 ;;
    esac
  elif [ "${ASK[status]:-}" = pending ] && [ -n "${ASK[assume_answer]:-}" ]; then
    said="${ASK[assume_answer]}"; pending=1
  else
    return 0
  fi
  pick="$(picked_option "${ASK[options]:-}" "$text")"
  if [ -n "$pick" ] && [ "${pick,,}" != "${said,,}" ]; then
    fm_set "$f" judge_override "$pick" judge_override_note "$where: $text" judge_override_at "$(now_iso)"
    queue_changed
    # A standing order's answer is the human's own rule, not a judge cell: nothing to demote.
    [ -n "${ASK[standing_order]:-}" ] || judge_demote_check "$f"
  elif [ -n "$pick" ]; then
    fm_set "$f" judge_override kept judge_override_note "$where: $text" judge_override_at "$(now_iso)"
    queue_changed
  elif [ -z "$pending" ] && [ "$where" = "in session" ]; then
    fm_set "$f" judge_override none
  fi
}

cmd_cancel() { close_ask cancelled "$@"; }
