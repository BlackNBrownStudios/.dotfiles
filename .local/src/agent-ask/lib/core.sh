# shellcheck shell=bash
# agent-ask lib/core.sh: Shared ask-store helpers: loading and finding asks, the queue waits and holders, field and line drops, the human floor and cancel checks, session lookups (alive, cwd, branch, transcript, live row), named-option parsing, close_ask and is_parked, and usage.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_runner_off <id>: success when the runner switch runner.<id>.ENABLED is no (agentctl disable <id>, the
# Settings page). A malformed override row counts as off, as agentctl-run refuses the call on one.
ask_runner_off() {
  [ "$(settings_runner_enabled "$1" "${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}/$1.conf")" != yes ]
}

# queue_waits <id>: whether an active agent-queue item is held behind this ask (an `ask:<id>` tag).
# Such an ask gates queued work, so a session reply never cancels it and no closer expires it: on
# 2026-11-07 a reply cancelled KZhaE0 under upwork-p2..p5 and the item would have waited for good.
# Its answer, the judge's included, releases the work (agent-queue ask_pending). The ids come from `agent-queue ask-holds`, read once per run (load_queue_asks).
queue_waits() {
  load_queue_asks
  [[ "$QUEUE_ASKS" == *" $1 "* ]]
}

load_queue_asks() {
  [ -z "${QUEUE_ASKS+set}" ] || return 0
  # QUEUE_READ: the read worked. A closer with no human (expire, settle_by_verdict) acts only then,
  # since an empty read would show every queue-held ask as free.
  QUEUE_HOLDS="$($AGENT_ASK_QUEUE_CMD ask-holds 2>/dev/null)" && QUEUE_READ=1 || QUEUE_READ=""
  QUEUE_ASKS=" $(cut -f2 <<<"$QUEUE_HOLDS" | tr '\n' ' ') "
}

# queue_holders <id>: the active items held behind this ask, `<slug><TAB><releasing options>` each.
queue_holders() {
  load_queue_asks
  awk -F'\t' -v OFS='\t' -v id="$1" '$2 == id { print $1, $3 }' <<<"$QUEUE_HOLDS"
}

# human_cancel <file> [<answer>]: the queue items the human asked for that this ask, once answered (given
# <answer>, that answer), could take off the queue (`agent-queue human-work`: its resume cancels, drops or
# board-less returns one, or it offers a cancel or drop option naming one and the answer is one),
# comma-joined; fails on none. A queue it cannot read fails toward the human, whatever the answer: an ask
# whose resume runs agent-queue or that offers cancel or drop is held, named "an item on a queue
# agent-ask could not read". Why: the judge answered PVqj0D, whose resume cancelled hc-820, a row
# the human requested (ar-5962); only the human drops their own work. Keep, park or return drops
# nothing, so the judge and agents give those (2026-12-07: four such asks waited on the human).
human_cancel() {
  local hits ans=()
  [ -z "${2:-}" ] || ans=(--answer "$2")
  if hits="$(AGENT_ASK_ROOT="$ASKS_ROOT" $AGENT_ASK_QUEUE_CMD human-work "$(field "$1" id)" "${ans[@]}" 2>/dev/null)"; then
    hits="$(paste -sd, - <<<"$hits" | sed 's/,/, /g')"
    [ -n "$hits" ] && printf '%s\n' "$hits"
  else
    grep -qE '^resume: .*agent-queue|^options: (.*\|)?(cancel|drop)(\||$)' "$1" &&
      echo "an item on a queue agent-ask could not read"
  fi
}

# human_floor <text> [<file> [<answer>]]: why an ask with this text is the human's by rule, worded to
# follow "the ask"; fails when it is not. Two rules: the ask names the judge's own reach (the policy's
# "Judge authority" list), which the judge never rules on, or, given its file, the answer (any, when
# none is given) could take work the human asked for off the queue (human_cancel).
human_floor() {
  local hit
  if hit="$(judge_floor_hit "$(judge_conf PROMPT "")" "$1" "Judge authority")"; then
    printf "names %s, the judge's own authority\n" "$hit"
  elif [ -n "${2:-}" ] && hit="$(human_cancel "$2" "${3:-}")"; then
    printf 'could take %s off the queue, work the human asked for\n' "$hit"
  else return 1; fi
}

# ask_set_of <file> <option>: the `key=value` the ask's `set:` names for that option (pipe-aligned
# with `options:`); nothing when it names none.
ask_set_of() {
  local i os=() ss=()
  IFS='|' read -r -a os <<< "$(field "$1" options)"; IFS='|' read -r -a ss <<< "$(field "$1" set)"
  for i in "${!os[@]}"; do [ "${os[i]}" = "$2" ] && { printf '%s' "${ss[i]:-}"; return 0; }; done
  return 0
}

# ask_sets_words <file>: why only the human answers an ask that carries `set:`, worded to follow
# "the ask"; fails on none. Only the human's own answer applies its setting (answer_setting), so an
# answer of the judge's, an agent's or a standing order's would close it with nothing applied, and
# the asker would ask again: YGMLab was answered and AlNjOu asked the same (ar-8181).
ask_sets_words() {
  local s; s="$(field "$1" set)"
  [ -n "${s//|/}" ] || return 1
  printf 'sets %s on its answer, which only the human gives\n' \
    "$(tr '|' '\n' <<<"$s" | sed -n 's/=.*//p' | sort -u | paste -sd, - | sed 's/,/, /g')"
}

load_ask() {
  ASK=()
  local line k
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in *': '*) ;; *) continue ;; esac
    k="${line%%: *}"
    [ -n "$k" ] && [ -z "${ASK[$k]+x}" ] && ASK[$k]="${line#*: }"
  done < "$1"
}

# path of an ask id, searching every project dir; prints nothing if not found (ask-store.sh)
find_ask() { ask_file "$1"; }

# queue_changed: the queue's one change signal. fleet-state.path watches this file, so a post,
# answer or cancel refreshes the fleet state document (and the phone) within seconds, not at
# the next 10-minute pass. The asks sit a directory down, where a watch on the root sees nothing.
# drop_field <file> <key>...: remove those keys' lines in one locked rewrite, so a stale value
# cannot outlive its verdict. The temp file sits beside the ask (ask_files reads only `*.md`), so
# the mv is a rename: from /tmp, a tmpfs, it was a copy that a killed judge could leave cut short.
drop_field() {
  (
    command -v flock >/dev/null 2>&1 && flock 9
    drop_lines "$@"
  ) 9>"$(dirname "$1")/.lock"
}

# drop_lines <file> <key>...: drop_field's rewrite, for a caller that already holds the lock.
drop_lines() {
  local f="$1" tmp; shift
  tmp="$(mktemp "$f.XXXXXX")"
  awk 'BEGIN { for (i = 1; i < ARGC - 1; i++) { k[ARGV[i]] = 1; ARGV[i] = "" } }
    { p = index($0, ": ") } !(p && substr($0, 1, p - 1) in k)' "$@" "$f" > "$tmp" && mv "$tmp" "$f"
}

queue_changed() { : > "$ASKS_ROOT/.changed" 2>/dev/null || true; }

# age_of <iso>: "5m", "3h", "2d" since an ask's `created`; empty when it does not parse.
age_of() {
  local c now d; c="$(date -d "$1" +%s 2>/dev/null)" || return 0
  now="$(date +%s)"; d=$(( now - c )); [ "$d" -lt 0 ] && d=0
  if [ "$d" -lt 3600 ]; then echo "$((d / 60))m"
  elif [ "$d" -lt 172800 ]; then echo "$((d / 3600))h"
  else echo "$((d / 86400))d"; fi
}

# wrap <indent> <text>: word-wrap to the card width, every line indented.
wrap() {
  local pad="$1" w; w=$(( ${CARD_WIDTH:-100} - ${#pad} )); [ "$w" -lt 20 ] && w=20
  printf '%s\n' "$2" | fold -s -w "$w" | sed -e "s/^/$pad/" -e 's/ *$//'
}

# card_slug <project>: its short name (project-name.sh project_slug), the one the questions
# panel rows use.
card_slug() { project_slug "$1"; }

# ask_board <project>: the notes board an ask's rows go on, project_board's (dotfiles -> agent-runtime),
# else the project's own name when the map names none.
ask_board() { local b; b="$(project_board "$1" 2>/dev/null)"; printf '%s\n' "${b:-$1}"; }

ask_files() {
  # $1 = project | --all  -> newline list of ask file paths
  if [ "${1:-}" = "--all" ]; then
    find "$ASKS_ROOT" -mindepth 2 -maxdepth 2 -name '*.md' 2>/dev/null
  else
    find "$ASKS_ROOT/$1" -mindepth 1 -maxdepth 1 -name '*.md' 2>/dev/null
  fi
}

# drop_arm <file>: the ask is not armed any more, and keeps no answer to assume.
drop_arm() { drop_field "$1" assume_at assume_answer "${@:2}"; }

# session_resumable <session id>: claude --resume can open it, because it has a Claude
# transcript. A headless run that owns an ask under another harness's id (a Codex thread) has
# none, so nothing offers to reopen it and its answer is given on the card.
session_resumable() { [ -n "$(session_transcript "$1")" ]; }

# session_cwd <claude session>: the directory the conversation started in, from the first
# transcript line that records one.
session_cwd() {
  local t; t="$(session_transcript "$1")"
  [ -n "$t" ] || return 0
  grep -m1 '"cwd":' "$t" | jq -r '.cwd // empty' 2>/dev/null
}

# session_branch <claude session>: the git branch the conversation last ran on, from the last
# transcript line that records one (a session can switch branches mid-run).
session_branch() {
  local t; t="$(session_transcript "$1")"
  [ -n "$t" ] || return 0
  # Only a top-level field counts: a message can quote the key.
  grep '"gitBranch":' "$t" | jq -rR 'fromjson? | objects | .gitBranch // empty | strings' 2>/dev/null | tail -1
}

# live_row <claude_session>: the agent-panel row of that session while it lives, else nothing. This
# machine's panel first, then each fleet worker's (fleet_panel_row), whose row carries `host`: a
# session placed on a worker is live there, so its answer is typed in there and it is never
# reopened here as a second copy.
live_row() {
  [ -n "${1:-}" ] || return 0
  local row=''
  command -v agent-panel >/dev/null 2>&1 &&
    row="$(agent-panel list --json 2>/dev/null | jq -cn --arg s "$1" '[inputs | select(.session_id == $s)] | .[:1][]')"
  [ -z "$row" ] || { printf '%s\n' "$row"; return 0; }
  fleet_panel_row "$1"
}

# in_dialog <live row>: the session sits in a permission/question dialog, where a paste would
# answer the dialog by accident.
in_dialog() { [ -n "$1" ] && [ "$(jq -r .status <<< "$1" 2>/dev/null)" = waiting ]; }

# session_alive <claude session id>: a Claude process holding that session is running
# (.local/lib/live-sessions.sh reads the per-process files in each account's sessions/ dir, in bash,
# so a card does not wait half a second on `agent-panel list` just to say whether the session ended).
session_alive() { live_session_alive "$1"; }

# session_titles: Claude session ids on stdin -> "<id><TAB><title>", the newest titled registry
# row per id. The card's request line and the questions panel's rows both read it here.
session_titles() {
  local ids reg
  ids="$(grep . | sed 's/.*/"session_id":"&"/')"
  [ -n "$ids" ] || return 0
  reg="$(store_dir sessions)" || return 2
  grep -hF -f <(printf '%s\n' "$ids") "$reg"/*/sessions.jsonl 2>/dev/null |
    jq -r 'select((.title // "") != "") | [.session_id, .title] | @tsv' 2>/dev/null |
    awk -F'\t' '{ t[$1] = $2 } END { for (s in t) print s "\t" t[s] }'
}

# named_options <options> <text>: each option of `a|b|c` that <text> names, case insensitive, one per
# line; nothing when it names none. The text that is exactly an option names it alone. Else an
# option counts as a whole word, and one seen only inside a longer named one does not count:
# approve-with-edits names one option, not approve as well. A one-letter option counts only as a
# token of its own, followed by punctuation, the end, or a list word ("a", "b: ...", "a (note)",
# "go with b", "a or b"), never by a word: "a new problem" is the article, which read
# "in session: New problem found: a ..." as option a (2026-11-07, ar-65).
named_options() {
  named_options_into "$@"
  [ "${#NAMED_OPTIONS[@]}" -eq 0 ] || printf '%s\n' "${NAMED_OPTIONS[@]}"
}

# named_options_into <options> <text>: named_options into the array NAMED_OPTIONS, in this shell,
# with no fork: answer_picks runs it once per answered ask, inside the judge call's 30s guard, and
# a subshell, grep and jq per ask cost seconds at 750 asks and timed the judge out (ar-2553).
named_options_into() {
  local opt other hits=() t="${2,,}" o
  local list='(or|and|vs|nor)' tail
  NAMED_OPTIONS=()
  t="${t#"${t%%[![:space:]]*}"}"; t="${t%"${t##*[![:space:]]}"}"
  # read, not an unquoted $1: that would also glob an option like `*` against the cwd.
  local opts=(); IFS='|' read -ra opts <<< "$1"
  for opt in "${opts[@]}"; do
    [ -n "$opt" ] && [ "${opt,,}" = "$t" ] && { NAMED_OPTIONS=("$opt"); return 0; }
  done
  for opt in "${opts[@]}"; do
    o="${opt,,}"
    if [[ "$o" =~ ^[[:alnum:]]$ ]]; then
      tail="($|[^[:alnum:][:space:]]|[[:space:]]+([^[:alnum:][:space:]]|$list([^[:alnum:]]|$)))"
      [[ "$t" =~ (^|[^[:alnum:]])$o$tail || "$t" =~ (^|[^[:alnum:]])${list}[[:space:]]+${o}([^[:alnum:]]|$) ]] && hits+=("$opt")
    else
      [ -n "$opt" ] && word_in "$o" "${2,,}" && hits+=("$opt")
    fi
  done
  for opt in "${hits[@]}"; do
    for other in "${hits[@]}"; do
      [ "$other" != "$opt" ] && [[ "${other,,}" == *"${opt,,}"* ]] && continue 2
    done
    NAMED_OPTIONS+=("$opt")
  done
  return 0
}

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

# named_option <options> <text>: the one option <text> names (named_options); nothing when it names
# none or more than one.
named_option() {
  named_options_into "$@"
  [ "${#NAMED_OPTIONS[@]}" -eq 1 ] && printf '%s' "${NAMED_OPTIONS[0]}"
}

# close_ask <status> <id> [reason...]: cancel, from the CLI or the questions panel's drop.
close_ask() {
  local to="$1" id="${2:-}"; shift 2 2>/dev/null || shift $#
  [ -n "$id" ] || { echo "usage: agent-ask cancel <id> [reason...]" >&2; return 2; }
  local f; f="$(find_ask "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  fm_set "$f" status "$to"
  fm_set "$f" closed_at "$(now_iso)"
  [ $# -gt 0 ] && fm_set "$f" closed_reason "$(oneline "$*")"
  queue_changed
  echo "$to $id" >&2
}

# is_parked <file>: a pending ask whose parked_until is still ahead.
is_parked() {
  local until; until="$(field "$1" parked_until)"
  [ -n "$until" ] && [[ "$until" > "$(now_utc)" ]]
}

usage() {
  awk 'NR==1 && /^#!/ {next} /^#/ {sub(/^# ?/,""); print; next} {exit}' "$0"
}
