# shellcheck shell=bash
# agent-ask lib/post.sh: The post verb: form and term checks, the options an ask on the human's work offers, blockers that join one ask, an ask's check and its settle (`check`), and waiting for the answer.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# human_work_options <file>: a filed ask that could take the human's work off the queue must offer
# drop or cancel, the only answers cancel_guard takes: none, or the approve|hold a gate gets by
# default, become drop|keep (its recommend and notes kept in place); other options refuse the post,
# since no answer of the human's could then be acted on. The ask keeps its kind: the judge may give
# an answer that drops nothing, and a drop or cancel stays the human's (human_floor with the answer).
# The queue reads the ask by its id, so post runs this on the file, before any reader is told of it.
human_work_options() {
  local floor opts
  floor="$(human_cancel "$1")" || return 0
  drop_evidence_refusal "$1" "$floor" || return 2
  opts="$(field "$1" options)"
  grep -qiE '(^|\|)(cancel|drop)(\||$)' <<<"$opts" && return 0
  case "$opts" in
    '' | 'approve|hold')
      FM_LOCKED=1 fm_set "$1" options "drop|keep"
      case "$(field "$1" recommend)" in approve) FM_LOCKED=1 fm_set "$1" recommend drop ;; hold) FM_LOCKED=1 fm_set "$1" recommend keep ;; esac ;;
    *)
      rm -f -- "$1"
      # gate: aa-human-work
      echo "agent-ask post: the ask could take $floor off the queue, work the human asked for, and agent-queue cancels or drops it only on a drop or cancel answer: post it again with --options 'drop=<what dropping does>|keep=<what keeping does>'" >&2
      return 2 ;;
  esac
}

# drop_evidence_refusal <file> <hits>: an approval to drop a duplicate or already-done item of the human's is no question: agent-queue
# drop --dup-of <live twin> | --done-by <merged PR> checks that evidence and closes it (ar-8459: 14 of 43 approvals in 7 days). Refuses
# the post (rc 1, the ask file removed) when the QUESTION says duplicate or done and `agent-queue drop-evidence` finds a live twin or
# merged PR in the ask's words for a hit; an ask whose question has no such wording, or that has no evidence, posts as before.
drop_evidence_refusal() {
  local text h ev k
  grep -qiE "$AGENT_ASK_DROP_EVIDENCE_WORDS" <<<"$(field "$1" question)" || return 0
  text="$(for k in question context option_notes recommend_why; do field "$1" "$k"; done)"
  while IFS= read -r h; do
    [[ "$h" =~ ^[A-Za-z0-9._+-]+$ ]] || continue
    ev="$($AGENT_ASK_QUEUE_CMD drop-evidence "$h" --text "$text" 2>/dev/null | awk 'NR == 1')" || true
    [ -n "$ev" ] || continue
    rm -f -- "$1"
    case "$ev" in
      dup-of\ *) ev="--dup-of ${ev#dup-of }" ;;
      *) ev="--done-by ${ev#done-by }" ;;
    esac
    echo "agent-ask post: $h has evidence it needs no run, so there is nothing to approve: agent-queue drop $h $ev --why \"<what is the same>\" closes it, and its board row with it. If it is not that work, say so in the question" >&2
    return 1
  done < <(tr ',' '\n' <<<"$2" | sed 's/^ *//')
  return 0
}

# undefined_terms <context> <text...>: the session-jargon terms in the text that the context never
# names, one per line. A term is a name for a machine: camelCase, a dotted name or file
# (scale.net.botsPredicted, scaling-net.md), snake_case, a --flag, a row or item id (ucp-526,
# agent-26) or a `backticked` span. Double-quoted text is left out: quoting the human is not
# jargon. A term counts as named only as a whole word, so ucp-5260 does not name ucp-526.
undefined_terms() {
  local ctx="$1" t; shift
  printf '%s\n' "$@" | sed -E 's/"[^"]*"//g' | {
    grep -oE -e '`[^`]+`' \
             -e '\b[a-z][a-z0-9]+[A-Z][a-z][A-Za-z0-9]*\b' \
             -e '\b[A-Za-z_][A-Za-z0-9_-]+(\.[A-Za-z_][A-Za-z0-9_-]+)+' \
             -e '\b[A-Za-z][A-Za-z0-9]*(_[A-Za-z0-9]+)+\b' \
             -e '(^|[^A-Za-z0-9-])--[a-z][a-z0-9-]*' \
             -e '\b[a-z]{2,5}-[0-9]{2,}\b'
  } | sed -E 's/^[^-`]*--/--/; s/^`(.*)`$/\1/' | awk '!seen[$0]++' | while IFS= read -r t; do
    grep -qFw -e "$t" <<<"$ctx" || printf '%s\n' "$t"
  done
}

# question_form_ok <question>: the one-line, ends-in-? form; says why and returns 1 when it is not.
question_form_ok() {
  local question="$1"
  # gate: aa-question-form
  if [ "${question: -1}" != "?" ] || [ "${#question}" -gt "$AGENT_ASK_QUESTION_MAX" ]; then
    echo "agent-ask post: the question is one line ending in '?', at most $AGENT_ASK_QUESTION_MAX characters (this one is ${#question}). Put the background in --context \"...\", what each option does in --options 'slug=meaning|slug=meaning', and why you recommend one in --why \"...\"." >&2
    return 1
  fi
}

# resume_form_ok <resume>: a `--resume` is a prompt for the ask-resume agent or `run: <command>`. One that
# opens with a fleet command (fleet-*, agent-*, ask-*: a sibling of this script) and no `run:` would reach the model as a
# prompt and never run the command (ar-6089, ask VmlrxU: `fleet-dispatch start --item ar-5588`).
resume_form_ok() {
  local first="${1%%[[:space:]]*}"
  [[ "$1" == run:* || -z "$first" || "$first" == */* ]] && return 0
  [[ "$first" =~ ^(fleet|agent|ask)- ]] && [ -f "$ASK_BIN/$first" ] || return 0
  echo "agent-ask post: --resume '$1' is a command, so ask-resume would hand it to a model as a prompt. Write it 'run: $1' to run it as one. A queue item that waits on this ask restarts when it is answered, with no resume; a 'start --item <slug>' of a requeued item is pointed at the live item of its row when it runs." >&2
  return 1
}

# post_args_parse <args>: cmd_post's flag loop. It sets cmd_post's own locals (project profile session agent task kind options recommend why resume wait question context audit_of previews blocker check sets) by dynamic scope, so they stay declared there. Returns 2 on a bad flag.
post_args_parse() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --project) project="$2"; shift 2 ;;
      --profile) profile="$2"; shift 2 ;;
      --session) session="$2"; shift 2 ;;
      --agent)   agent="$2"; shift 2 ;;
      --task)    task="$2"; shift 2 ;;
      --kind)    kind="$2"; shift 2 ;;
      --options) options="$2"; shift 2 ;;
      --recommend) recommend="$2"; shift 2 ;;
      --why)     why="$2"; shift 2 ;;
      --resume)  resume="$2"; shift 2 ;;
      --context) context="$2"; shift 2 ;;
      --audit-of) audit_of="$2"; shift 2 ;;
      --check)   check="${2:-}"; shift 2 ;;
      --set)     sets="${2:-}"; shift 2 ;;
      --blocker) blocker="$(blocker_key "${2:-}")"; shift 2
                 [[ "$blocker" == ?*/?*:?* ]] || { echo "agent-ask post: --blocker is <owner/repo>:<cause>, e.g. kblack0610/.dotfiles-private:billing" >&2; return 2; } ;;
      --preview) [ $# -ge 2 ] && [ -f "$2" ] && [[ "$2" != *[$'|\t\n']* ]] || { echo "agent-ask post: no preview file ${2:-} (or its path has a |, tab or newline)" >&2; return 2; }
                 previews+="${previews:+|}$(realpath "$2")"; shift 2 ;;
      --wait)    wait=1; shift ;;
      --) shift; question="$*"; break ;;
      -*) echo "agent-ask post: unknown flag $1" >&2; return 2 ;;
      *)  question="$*"; break ;;
    esac
  done
  return 0
}

# post_options_split: `slug=meaning` options: the slugs alone stay in `options:`, the meanings go pipe-aligned
# into `option_notes:`. Reads and sets cmd_post's locals options and option_notes by dynamic scope. Returns 2 when an option has no meaning.
post_options_split() {
  local o bare="" parts=()
  IFS='|' read -r -a parts <<< "$options"
  options=""
  for o in "${parts[@]}"; do
    local slug="${o%%=*}" note=""
    [ "$slug" != "$o" ] && note="${o#*=}"
    slug="$(oneline "$slug")"; note="$(oneline "$note")"
    options+="${options:+|}$slug"; option_notes+="${option_notes:+|}$note"
    [ -n "$note" ] || bare+="${bare:+, }$slug"
  done
  # Every option carries its meaning: a bare label is what the judge defers on (unclear-ask)
  # and what the human cannot weigh from a board.
  if [ -n "$bare" ]; then
    echo "agent-ask post: every option needs its meaning, --options 'slug=what it does|slug=what it does' (no meaning: $bare)." >&2
    return 2
  fi
}

# post_warn_undefined <context> <question> <option_notes, pipes as spaces> <why> -> a stderr warning for a session term the context never names
# A term the human reads before the context (the question, each option's meaning, the why)
# that --context never names is a warning, not a refusal (the human released that gate,
# 2026-11-22: it refused 318 posts). 2026-11-09: YVyqvq led with scale.net.botsPredicted, its
# context with "ucp-526 phase 3", and the human could only reply "whats happening here?".
post_warn_undefined() {
  local undefined
  undefined="$(undefined_terms "$1" "$2" "$3" "$4" | paste -sd, - | sed 's/,/, /g')"
  if [ -n "$undefined" ]; then
    echo "agent-ask post: warning: the human reads this ask cold, and its session terms ($undefined) are not defined: open --context with one plain-words line naming each and saying what it is and why it matters to them, or say it in plain words instead." >&2
  fi
}

# post_check_project <project>: an explicit --project must be the canonical name, or the ask files where no reader looks
# for it. The resolver's own answer (no --project) is canonical by construction. Returns 2 when it is not.
post_check_project() {
  project_known "$1"
  [ $? = 1 ] && { echo "agent-ask post: '$1' is not a canonical project (project-map.json)" >&2; return 2; }
  return 0
}

# post_session_name <session> -> the session label: an ask from inside tmux names its tmux session unless told otherwise; that name is a
# label for people. Ownership is the asking Claude session's id, recorded always: agents pass
# their own tmux name as --session, and the tmux name is shared by every window in it and by
# every later session that reuses it, so matching on it held unrelated sessions open.
post_session_name() {
  local session="$1"
  if [ -z "$session" ] && [ -n "${TMUX:-}" ]; then
    session="$(tmux display-message -p ${TMUX_PANE:+-t "$TMUX_PANE"} '#{session_name}' 2>/dev/null)"
  fi
  printf '%s' "$session"
}

# post_one_per_session <owner> <blocker>: One open question per session: the board is then one row per session, and a session with
# several decisions asks them as one. 2026-11-05: 22 sessions had posted bursts of 2 to 6 asks
# minutes apart (54 extra rows), one trader session 6 in the same second. Returns 2 when <owner> has one pending.
post_one_per_session() {
  [ -n "$1" ] || return 0
  local f mine b
  while IFS= read -r f; do
    [ "$(field "$f" status)" = pending ] || continue
    mine="$(basename "$f" .md)"
    # An ask a queue item holds is handed over: the item waits on it, the session does not.
    ! queue_waits "$mine" || continue
    # A blocker ask is shared by every session it stops, not this session's own question: it leaves
    # room for one question of the session's own, and the same blocker attaches below. A second,
    # different blocker is a second question.
    b="$(field "$f" blocker)"
    [ -z "$b" ] || { [ -n "$2" ] && [ "$b" != "$2" ]; } || continue
    echo "agent-ask post: this session already has pending ask $mine: \"$(field "$f" question)\"" >&2
    echo "One open question per session. Fold this decision into that one: agent-ask cancel $mine superseded, then post one question that covers both (several decisions -> options like 'take-all=<each recommendation>|one-by-one=go through them here', the per-decision detail in --context). If $mine is moot, cancel it and post this one." >&2
    return 2
  done < <(grep -lx "claude_session: $1" "$ASKS_ROOT"/*/*.md 2>/dev/null)
  return 0
}

# post_kind_floor <kind> <ask text> -> the kind to file: a known kind stays, an unknown one is a question, and an ask on the human's floor is an approval
post_kind_floor() {
  local kind="$1" floor
  case "$kind" in question|gate|approval) ;; *) kind="question" ;; esac
  if [ "$kind" != approval ] && floor="$(human_floor "$2")"; then
    kind=approval
    echo "agent-ask post: the ask $floor, so it is an approval for the human" >&2
  fi
  printf '%s' "$kind"
}

# post_check_recommend <options> <recommend> <why>: A recommendation that is not one of the offered options is a bug in the caller, and a
# silent one: the picker would mark nothing and the human would never know it was meant to
# advise. Refuse (return 2) rather than drop it.
post_check_recommend() {
  if [ -n "$2" ]; then
    case "|$1|" in
      *"|$2|"*) ;;
      *) echo "agent-ask post: --recommend '$2' is not one of '$1'" >&2; return 2 ;;
    esac
  fi
  [ -z "$3" ] || [ -n "$2" ] ||
    { echo "agent-ask post: --why says why the --recommend option is the one; give --recommend too" >&2; return 2; }
}

# post_check <kind> <audit_of> <question> <blocker> <options> <recommend>: settles cmd_post's local check (dynamic
# scope, so the CHECK_RAN cache survives): an ask that says gh is signed out gets the gh check when it
# gave none (see "THE CHECK"). Returns 2 when the check already passes here, since the ask would wait
# on nothing, or when a passing check could not pick an option. An approval is the human's by rule,
# and an audit quotes another ask's question, so neither carries a check.
post_check() {
  [ -z "$check" ] && [ "$1" != approval ] && [ -z "$2" ] && gh_login_ask "$3" "$4" && check="$GH_CHECK"
  [ -n "$check" ] || return 0
  case "$check" in *$'\n'*) echo "agent-ask post: --check is one line, run with bash -c" >&2; return 2 ;; esac
  if [ "$1" = approval ] || [ -n "$2" ]; then
    echo "agent-ask post: --check settles a question or gate; an approval and an audit are the human's own review" >&2
    return 2
  fi
  if check_passes "$FLEET_HOST" "$check"; then
    echo "agent-ask post: its check passes on $FLEET_HOST ($check), so what it asks for is done already and the ask would wait on nothing. Rerun the step that failed; if it still fails, the cause is something else, so find it and ask about that." >&2
    return 2
  fi
  return 0
}

# post_sets_check: settles cmd_post's locals sets and option_notes (dynamic scope). --set is one
# `key=value` per option, pipe-aligned with --options (an empty entry sets nothing): a registry key
# that is not locked, with a value of its type and bounds. Each option that sets one gets ", sets
# <key> to <value>" on its meaning, so the card says what that answer does. Then a --check that reads
# `settings get <key>` of a who: human key needs a --set entry for that key: only the human moves it,
# and an answer that applied nothing could only be asked again (ar-8181). Returns 2 on a refusal.
post_sets_check() {
  local os=() ss=() ns=() i e k v why re rest
  [ -n "${sets//|/}" ] || sets=""
  if [ -n "$sets" ]; then
    [ -n "$options" ] || { echo "agent-ask post: --set needs --options: one key=value per option, in the same order, '|' between" >&2; return 2; }
    IFS='|' read -r -a os <<< "$options"; IFS='|' read -r -a ss <<< "$sets"; IFS='|' read -r -a ns <<< "$option_notes"
    [ "${#ss[@]}" -le "${#os[@]}" ] || { echo "agent-ask post: --set has ${#ss[@]} entries and --options ${#os[@]} options; one entry per option, empty for an option that sets nothing (a value holds no '|')" >&2; return 2; }
    for i in "${!ss[@]}"; do
      e="${ss[i]}"; [ -n "$e" ] || continue
      k="${e%%=*}"; v="${e#*=}"
      [ -n "$k" ] && [ "$k" != "$e" ] || { echo "agent-ask post: --set entry '$e' is not key=value" >&2; return 2; }
      if settings_locked "$k"; then echo "agent-ask post: --set: $(settings_locked_words "$k")" >&2; return 2; fi
      why="$(settings_check "$k" "$v")" || { echo "agent-ask post: --set: $why" >&2; return 2; }
      ns[i]="${ns[i]}, sets $k to $v"
    done
    # post_options_split gave every option its meaning, so ns has one note per option.
    option_notes="$(printf '%s|' "${ns[@]}")"; option_notes="${option_notes%|}"
  fi
  # Every `settings get <key>` the check reads, the key bare or quoted.
  re='(^|[^[:alnum:]_.-])settings[[:space:]]+get[[:space:]]+["'"'"']?([^][:space:]'"'"'"|;&)]+)'
  rest="$check"
  while [[ "$rest" =~ $re ]]; do
    k="${BASH_REMATCH[2]}"; rest="${rest#*"${BASH_REMATCH[0]}"}"
    settings_who_human "$k" || continue
    [[ "|$sets|" == *"|$k="* ]] && continue
    echo "agent-ask post: its --check reads $k, a who: human setting that only the human moves, and no --set names it: add --set '$k=<value>|' (one entry per option, in --options order) so their answer on agent-web applies it; without it the answer applies nothing and the ask could only be asked again" >&2
    return 2
  done
  return 0
}

# post_blocker_lock: takes the blocker lock on cmd_post's local fd variable blk; dynamic scope, because the fd must outlive this call
post_blocker_lock() {
  mkdir -p "$ASKS_ROOT" 2>/dev/null
  exec {blk}>"$ASKS_ROOT/.blocker.lock"
  command -v flock >/dev/null 2>&1 && flock "$blk"
}

# post_new_file <project> -> the path of a new ask file under that project's dir; returns 1 when the dir or the file cannot be made
post_new_file() {
  local dir="$ASKS_ROOT/$1" file
  mkdir -p "$dir" 2>/dev/null || { echo "agent-ask: cannot mkdir $dir" >&2; return 1; }
  # mktemp gives an atomic, collision-free id; strip dir + .md for the bare id.
  file="$(mktemp "$dir/XXXXXX.md")" || { echo "agent-ask: mktemp failed" >&2; return 1; }
  printf '%s\n' "$file"
}

# post_write_ask <file> <id>: writes the ask's front matter from cmd_post's locals (dynamic scope: project profile session owner agent task kind question options option_notes context recommend why resume audit_of previews blocker check sets)
post_write_ask() {
  {
    printf 'id: %s\n'         "$2"
    printf 'project: %s\n'    "$project"
    printf 'profile: %s\n'    "$(oneline "$profile")"
    printf 'session: %s\n'    "$(oneline "$session")"
    printf 'claude_session: %s\n' "$(oneline "$owner")"
    printf 'agent: %s\n'      "$(oneline "$agent")"
    printf 'task: %s\n'       "$(oneline "${task:-${AGENT_QUEUE_ITEM:-}}")"
    printf 'kind: %s\n'       "$kind"
    printf 'created: %s\n'    "$(now_iso)"
    printf 'status: pending\n'
    printf 'question: %s\n'   "$(oneline "$question")"
    printf 'options: %s\n'    "$(oneline "$options")"
    printf 'option_notes: %s\n' "$option_notes"
    printf 'context: %s\n'    "$(oneline "$context")"
    # Which option the ASKING agent would pick, and why it is a separate field rather than a
    # sentence in the question: a recommendation buried in 900 characters of prose is a
    # recommendation the human reads only if they open the ask. As a field the picker can
    # mark it, the way any decent approval UI does.
    printf 'recommend: %s\n'  "$(oneline "$recommend")"
    printf 'recommend_why: %s\n' "$(oneline "$why")"
    printf 'answer: \n'
    printf 'answered_at: \n'
    printf 'answered_by: \n'
    printf 'resume: %s\n'     "$(oneline "$resume")"
    # empty until somebody actually RUNS `resume`. An ask that is answered but not
    # resumed is a decision the system has not acted on yet - see the header.
    printf 'resumed_at: \n'
    [ -z "$audit_of" ] || printf 'audit_of: %s\n' "$(oneline "$audit_of")"
    [ -z "$previews" ] || printf 'previews: %s\n' "$(oneline "$previews")"
    [ -z "$blocker" ] || printf 'blocker: %s\n' "$blocker"
    [ -z "$check" ] || printf 'check: %s\nhost: %s\n' "$check" "$FLEET_HOST"
    [ -z "$sets" ] || printf 'set: %s\n' "$sets"
  } > "$1"
}

# post_settle <file> <kind> <extra> <wait>: what settles a judged ask before any answer of the
# judge's own. An older ask on the same question settles it, and a joined ask prints the one it
# joined, as a shared blocker does (joined_reply); then a knowledge route and a standing order
# (ask/route.rs). Returns 10 when neither settled it and post goes on, else the status post returns.
post_settle() {
  local f="$1" settled rc=0
  settled="$(ask_store settle-by-verdict -- "$f")" || settled=""
  if [[ "$settled" == joined\ * ]]; then
    joined_reply "$(ask_file "${settled#joined }")" "This question" "the same question" "$4"
    return
  fi
  ask_store route-knowledge -- "$f" "$2" "$3" || rc=$?
  [ "$rc" -eq 1 ] || return "$rc"
  ask_store standing-settle -- "$f" "$3" "$4" || return 10
}

# post_judge_step <file> <id> <kind> <settle key> <wait> -> returns 10 to go on filing, else the status cmd_post returns
# The judge runs before the asker is told anything: a type it answers live comes back as the
# answer, and the asker goes on. The timeout is a guard on an external model call (a stuck one
# leaves the pending ask an error verdict, which the next assume-due pass judges once more), not
# a wait for an event.
post_judge_step() {
  ask_runner_off ask-judge && return 10
  ask_store judge-guarded -- "$1" "$(ask_store timed-out-reason)"
  # A same-question ask or a knowledge route settles it before any answer of the judge's own.
  local rc=0
  post_settle "$1" "$3" "$4" "$5" || rc=$?
  [ "$rc" -eq 10 ] || return "$rc"
  if ask_store answer-live -- "$1"; then
    if [ "$5" -eq 1 ]; then field "$1" answer; else printf '%s\n' "$2"; fi
    return 0
  fi
  return 10
}

# post_deliver <file> <id> <wait>: tells the asker: renders the ask in an attended session, then waits for the answer (--wait) or prints the id
# A session the human is attached to asks in the conversation AND here: the file is what every
# board and the shepherd read, and the session shows the same text, rendered from the file, in
# its own pane. No page per ask: the pane already has it, and `hub needs --page` pages asks new
# above the bar, grouped and capped by channels.toml [pager.needs]. A page per ask was 53 a day.
post_deliver() {
  if [ "${CLAUDE_CODE_SESSION_ATTENDED:-0}" = 1 ]; then
    { render_ask "$1"
      echo "End your turn on this question and its numbered options as written above, never on 'filed as ask $2'."
    } >&2
  fi

  # SECONDARY path: block until answered, then print the answer to stdout.
  # Producers that are headless must NOT use this.
  [ "$3" -eq 0 ] || { wait_answer "$1"; return; }

  # async default: just print the id (the producer records it, then exits)
  printf '%s\n' "$2"
}

# cmd_post: a queue item's session asks for its item, so `task:` is $AGENT_QUEUE_ITEM unless --task names one:
# requeue_waiting and ask-resume (the resume item takes that item's row) find it without the session. The
# floor check reads only the poster's own words, never that default.
cmd_post() {
  local project="" profile="" session="" agent="" task="" kind="question" \
        options="" recommend="" why="" resume="" wait=0 question="" context="" audit_of="" previews="" blocker="" check="" sets=""
  post_args_parse "$@" || return
  [ -n "$question" ] || { echo "agent-ask post: no question given" >&2; return 2; }
  question="$(oneline "$question")"
  { question_form_ok "$question" && resume_form_ok "$resume"; } || return 2
  local option_notes=""
  [ -z "$options" ] || post_options_split || return
  blocker="$(derive_blocker "$blocker" "$resume$audit_of" "$kind" "$question ${option_notes//|/ }" "$task $question $context $options $option_notes $why")" # a known human-only action joins its pending ask
  post_warn_undefined "$context" "$question" "${option_notes//|/ }" "$why"
  if [ -n "$project" ]; then
    post_check_project "$project" || return
  else
    project="$(resolve_project)"
  fi
  # A supervised runner names itself, so its pass can be scored BLOCKED: agent-proof.sh's
  # proof_blocked matches a pending ask on this field, which is how "waiting on the human"
  # stops reading as WORKED or NOOP.
  [ -n "$agent" ] || agent="${AGENTCTL_NAME:-}"
  local owner="${CLAUDE_CODE_SESSION_ID:-}"
  session="$(post_session_name "$session")"
  post_one_per_session "$owner" "$blocker" || return
  kind="$(post_kind_floor "$kind" "$task $question $context $options $option_notes $why")"
  # a gate with no explicit options defaults to a yes/hold decision
  [ "$kind" != question ] && [ -z "$options" ] && options="approve|hold"
  post_check_recommend "$options" "$recommend" "$why" || return
  local blk="" shared=""
  post_check "$kind" "$audit_of" "$question" "$blocker" "$options" "$recommend" || return
  post_sets_check || return

  # One blocker, one ask: a pending ask on the same blocker takes this session as another
  # `claude_session:` line and post prints its id, so the answer reaches every session waiting on
  # it. 2026-11-16: GitHub billing on .dotfiles-private drew 9 pending asks, one per session. A post
  # with its own --resume stays apart: that command is its poster's. The blocker lock spans the
  # lookup and the new file, so sessions that hit the blocker at once file one ask between them.
  if [ -n "$blocker" ] && [ -z "$resume" ]; then
    post_blocker_lock
    shared="$(blocker_ask "$blocker")"
    if [ -n "$shared" ] && join_blocker "$shared" "$owner" "$context"; then
      exec {blk}>&-
      joined_reply "$shared" "This blocker" "blocker $blocker" "$wait"
      return
    fi
  fi

  local file id
  file="$(post_new_file "$project")" || return
  id="$(basename "$file" .md)"

  post_write_ask "$file" "$id"
  [ -z "$blk" ] || exec {blk}>&-
  human_work_options "$file" || return; queue_changed

  local rc=0
  post_judge_step "$file" "$id" "$kind" "$blocker$audit_of$resume" "$wait" || rc=$?
  [ "$rc" -eq 10 ] || return "$rc"
  post_deliver "$file" "$id" "$wait"
}

# wait_answer <file>: post --wait's poll until the ask is answered (print the answer) or cancelled.
wait_answer() {
  local st
  while :; do
    st="$(field "$1" status)"
    [ "$st" = answered ] && { field "$1" answer; return 0; }
    if [ "$st" = cancelled ]; then
      # A sweep that joined it to an older ask on the same question: that one's answer is this one's.
      local why to; why="$(field "$1" closed_reason)"
      if [[ "$why" == "joined "* ]] && to="$(ask_file "$(sed -E 's/^joined ([^:]+):.*/\1/' <<<"$why")")" && [ -n "$to" ]; then
        set -- "$to"; continue
      fi
      echo "agent-ask: $(field "$1" id) cancelled" >&2; return 1
    fi
    sleep 5
  done
}

# blocker_key <text>: the key as stored: lowercase, no github URL or git@ prefix, no .git or trailing
# slash on the repo, spaces as dashes.
blocker_key() {
  oneline "$1" | tr '[:upper:] ' '[:lower:]-' |
    sed -E 's#^((https?://)?(www\.)?github\.com/|git@github\.com:)##; s#/*:#:#; s#\.git:#:#'
}

# derive_blocker <blocker> <resume or audit> <kind> <text> <floor text>: the post's blocker. One it was given
# stays; a post with its own resume, an audit, an approval or one the human floor makes an approval
# gets none; else the one human-only action in human-actions.conf the text names, as its key, and
# nothing when it names none or several (a post that asks two things is its own ask).
derive_blocker() {
  local row keys=()
  if [ -n "$1$2" ] || [ "$3" = approval ] || [ ! -r "$AGENT_ASK_ACTIONS_CONF" ]; then printf '%s\n' "$1"; return 0; fi
  while IFS= read -r row; do
    case "$row" in ''|'#'*) continue ;; esac
    grep -Eiq -- "${row#*=}" <<<"$4" 2>/dev/null || continue
    keys+=("${row%%=*}")
  done < "$AGENT_ASK_ACTIONS_CONF"
  if [ "${#keys[@]}" -eq 1 ] && ! human_floor "$5" >/dev/null; then printf '%s\n' "${keys[0]}"; fi
  return 0
}

# blocker_ask <key>: the oldest pending ask on that blocker that can take another session: one with
# no resume of its own command. One routed to the human's sheet whose hold still stands counts as
# pending (routed_hold_stands): a second post would file a second row for the same act.
blocker_ask() {
  local f
  while IFS= read -r f; do
    load_ask "$f"
    [ "${ASK[status]:-}" = pending ] || ask_store routed-hold-stands -- "$f" || continue
    [ -z "${ASK[resume]:-}" ] || [ "${ASK[resume]}" = "$REOPEN_RESUME" ] || continue
    printf '%s\t%s\n' "${ASK[created]:-}" "$f"
  done < <(grep -lxF "blocker: $1" "$ASKS_ROOT"/*/*.md 2>/dev/null) | sort | awk -F'\t' 'NR == 1 { print $2 }'
}

# ask_sessions <file>: every session waiting on the ask, the asker first, one per line.
ask_sessions() { sed -n 's/^claude_session: \(..*\)$/\1/p' "$1" 2>/dev/null; }

# attach_session <file> <sid>: one more session waits on the ask, once. Fails, writing nothing, when
# the ask was answered or cancelled since it was found; a routed one stays open while its hold stands
# (routed_hold_stands).
attach_session() {
  (
    command -v flock >/dev/null 2>&1 && flock 9
    [ "$(field "$1" status)" = pending ] || ask_store routed-hold-stands -- "$1" || exit 1
    grep -qxF "claude_session: $2" "$1" || printf 'claude_session: %s\n' "$2" >> "$1"
  ) 9>"$(dirname "$1")/.lock" || return 1
  queue_changed
}

# joined_reply <ask file> <attended subject> <headless subject> <wait>: a post that joined an
# existing ask (a shared blocker, or the same question) says so, then prints that ask's id or,
# with --wait, its answer. One routed to the human's sheet (`routed_hold:`) has no answer to wait
# for: the session waits on that hold, told on its release, and post exits 2 as a routed post does.
joined_reply() {
  local id; id="$(basename "$1" .md)"
  if ask_store is-routed -- "$1"; then
    echo "agent-ask post: no ask filed: $3 is already an action on the human's sheet (ask $id); work that needs it waits on 'agent-hold check $(field "$1" routed_hold)', and its release tells this session." >&2
    return 2
  fi
  if [ "${CLAUDE_CODE_SESSION_ATTENDED:-0}" = 1 ]; then
    { render_ask "$1"
      echo "$2 is already ask $id; this session waits on it too, and its answer comes here. End your turn on this question and its numbered options as written above."
    } >&2
  else
    echo "agent-ask post: $3 is already ask $id; this session waits on it too" >&2
  fi
  if [ "$4" -eq 1 ]; then wait_answer "$1"; else printf '%s\n' "$id"; fi
}

# add_context <file> <text>: a post that joined a blocker ask adds its context to that ask's, so one
# ask lists every case its blocker holds (agent-land's gate-change ask lists each held PR on one card
# instead of an ask per PR; 28 of those by 2026-11-29, ar-6743). The context is entries split by
# "; ", each keyed by its text before ": " when that ends in "#<n>" (agent-land's "<owner/repo>#<n>:
# <what to do>"), else by its whole text: a new entry replaces the one with its key, so a PR is listed
# once with its latest instruction, and two sessions' plain-words lines both stay.
context_key() { if [[ "${1%%: *}" =~ \#[0-9]+$ ]]; then printf '%s' "${1%%: *}"; else printf '%s' "$1"; fi; }
add_context() {
  local text; text="$(oneline "$2")"
  [ -n "$text" ] || return 0
  (
    command -v flock >/dev/null 2>&1 && flock 9
    local cur e out='' key; key="$(context_key "$text")"
    cur="$(field "$1" context)"
    while IFS= read -r e; do
      [ -z "$e" ] || [ "$(context_key "$e")" = "$key" ] || out+="${out:+; }$e"
    done < <(printf '%s\n' "${cur//; /$'\n'}")
    out+="${out:+; }$text"
    [ "$out" = "$cur" ] || FM_LOCKED=1 fm_set "$1" context "$out"
  ) 9>"$(dirname "$1")/.lock"
  queue_changed
}

# join_blocker <file> <sid> <context>: a post on a blocker joins its pending ask: the session waits on
# it (none to attach when empty) and its context joins the card's. Fails only as attach_session does.
join_blocker() {
  { [ -z "$2" ] || attach_session "$1" "$2"; } || return 1
  add_context "$1" "$3" || true # the card's list is best-effort: a failed write never files a second ask
}

# detach_session <file> <sid>: the session no longer waits on the ask; when it was the asker, the
# next session becomes it.
detach_session() {
  (
    command -v flock >/dev/null 2>&1 && flock 9
    local tmp had; tmp="$(mktemp)"; had="$(grep -c '^reopen: ' "$1")"
    grep -vxF -e "claude_session: $2" -e "reopen: $2" "$1" > "$tmp" && mv "$tmp" "$1"
    # The last session that asked to be reopened left: nothing is left to reopen, and a resume still
    # set would read as an ask from before the reopen: lines and reopen whichever session is first.
    if [ "$had" -gt 0 ] && ! grep -q '^reopen: ' "$1" && [ "$(field "$1" resume)" = "$REOPEN_RESUME" ]; then
      FM_LOCKED=1 fm_set "$1" resume ""
    fi
  ) 9>"$(dirname "$1")/.lock"
  queue_changed
}

# gh_login_ask <question> <blocker>: whether the ask says gh is signed out: a `<host>/gh:auth` blocker,
# or a question asking you to run `gh auth login` or saying gh or GitHub is signed or logged out or
# lost its login. Quoted text is someone else's words, so it is left out.
gh_login_ask() {
  [[ "$2" == */gh:auth ]] && return 0
  tr '[:upper:]' '[:lower:]' <<<"$1" | sed -E 's/"[^"]*"//g' | grep -Eq \
    'you (please )?run gh auth login|(^|[^a-z])(gh|github)([^a-z][^.?]{0,40})?((signed|logged) out|lost (its|the) login)|(signed|logged) out of (gh|github)'
}

check_passes() {
  local key="$1"$'\t'"$2"
  if [ -z "${CHECK_RAN["$key"]:-}" ]; then
    local rc=0   # fleet_host_run runs it here when $1 is this machine
    fleet_host_run "$1" timeout "$AGENT_ASK_CHECK_TIMEOUT" bash -c "$2" >/dev/null 2>&1 < /dev/null || rc=$?
    CHECK_RAN["$key"]=$rc
  fi
  [ "${CHECK_RAN["$key"]}" = 0 ]
}

# check_answer <file>: what a passing check answers: the recommendation, or for an ask with no
# options a line saying it is done. Fails when the answer would not release every queue item held on
# the ask (its `ask:<id>=<options>` tag names others), or the ask has options and no recommendation.
check_answer() {
  local f="$1" ans want
  if [ -n "$(field "$f" options)" ] && [ -n "$(field "$f" recommend)" ]; then
    ans="$(field "$f" recommend)"
  else
    ans="done: its check passed on $(field "$f" host) at $(date +%H:%M) ($(field "$f" check)). Rerun the step that needed it."
  fi
  while IFS=$'\t' read -r _ want; do
    [ -z "$want" ] || case "+${want,,}+" in *"+${ans,,}+"*) ;; *) return 1 ;; esac
  done < <(queue_holders "$(field "$f" id)")
  printf '%s\n' "$ans"
}

# check_settle <file>: answer a pending ask as the judge (rule `check`) when its check passes on its
# host, a parked one too, since what it waits on is done. The answer delivers to every waiting
# session and releases the queue items held on the ask. Left to the human: an approval, an audit,
# one the judge marked human-only, one whose check answer could take the human's work off the queue
# (human_cancel), and one check_answer finds no answer for. The verdict replaces the judge's whole
# cell, so an override of this answer counts against no type.
check_settle() {
  local f="$1" host cmd ans
  [ "$(field "$f" status)" = pending ] || return 1
  cmd="$(field "$f" check)"; host="$(field "$f" host)"
  [ -n "$cmd" ] && [ -n "$host" ] || return 1
  [ "$(field "$f" kind)" != approval ] && [ -z "$(field "$f" audit_of)" ] && [ "$(field "$f" judge_human_only)" != true ] || return 1
  ans="$(check_answer "$f")" && check_passes "$host" "$cmd" || return 1
  ! human_floor "$(field "$f" question) $(field "$f" options)" "$f" "$ans" >/dev/null || return 1
  # shellcheck disable=SC2086 # a word list
  drop_field "$f" $VERDICT_FIELDS
  ask_store judge-record -- "$f" "answer:$ans" check "its check passed on $host at $(date +%H:%M): $cmd" ""
  cmd_answer --by judge "$(field "$f" id)" "$ans"
}

# cmd_check <id> '<command>': give a pending ask the command that proves what it asks for is done,
# run on this machine, and settle it at once when it passes; assume-due runs it each pass after.
# The asker that finds the act done gives the proof, not a claim (`recommend` records a claim, which
# leaves an ask the judge sent to the human waiting on them). Ask Rc359I, 2026-12-03: its why said
# razer ssh worked since 12-02 14:20, and its high H2 item waited for the human until 12-03 10:36.
cmd_check() {
  [ "$#" -eq 2 ] && [ -n "$1" ] && [ -n "$2" ] && [[ "$2" != *$'\n'* ]] ||
    { echo "usage: agent-ask check <id> '<command>' (one quoted line, run with bash -c)" >&2; return 2; }
  local id="$1" cmd="$2"
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  [ "$(field "$f" status)" = pending ] || { echo "agent-ask check: $id is $(field "$f" status); only a pending ask takes a check" >&2; return 1; }
  if [ "$(field "$f" kind)" = approval ] || [ -n "$(field "$f" audit_of)" ]; then
    echo "agent-ask check: $id is an approval or an audit, the human's own review; a check settles a question or gate" >&2; return 2
  fi
  local floor
  if floor="$(human_floor "$(field "$f" question) $(field "$f" options)")"; then
    echo "agent-ask check: $id ${floor%$'\n'}, so only the human answers it" >&2; return 2
  fi
  fm_set "$f" check "$cmd" host "$FLEET_HOST"
  queue_changed
  load_queue_asks
  if check_settle "$f"; then return 0; fi
  if [ "$(field "$f" status)" = pending ]; then
    echo "agent-ask check: $id keeps its check ($cmd); it does not settle it now, so assume-due runs it each pass and answers once it passes" >&2
  fi
}
