# shellcheck shell=bash
# agent-ask lib/queue.sh: The queue waits and holders an ask can sit behind, the runner switch, the notes board an ask's rows go on, the human floor and the human-cancel check, and the `set:` an answer applies.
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
# "the ask"; fails on none. Only the human's own answer applies its setting (ask/answer.rs setting), so an
# answer of the judge's, an agent's or a standing order's would close it with nothing applied, and
# the asker would ask again: YGMLab was answered and AlNjOu asked the same (ar-8181).
ask_sets_words() {
  local s; s="$(field "$1" set)"
  [ -n "${s//|/}" ] || return 1
  printf 'sets %s on its answer, which only the human gives\n' \
    "$(tr '|' '\n' <<<"$s" | sed -n 's/=.*//p' | sort -u | paste -sd, - | sed 's/,/, /g')"
}

# ask_board <project>: the notes board an ask's rows go on, project_board's (dotfiles -> agent-runtime),
# else the project's own name when the map names none.
ask_board() { local b; b="$(project_board "$1" 2>/dev/null)"; printf '%s\n' "${b:-$1}"; }
