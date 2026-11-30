# shellcheck shell=bash
# agent-ask lib/view.sh: Rendering and reading asks: render_ask and the story card (card, decision), list, count, the answer route, and trace with its Langfuse lookup.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# judge_line: the loaded ask's (load_ask) judge verdict as one line, worded as agent-web's
# judgeText words it: what the judge did or would do, the rule that decided it, an override,
# then its reason. "deferred" is a call that left the ask to the human. An armed ask says its
# deadline, as the clock in `assume_at`.
judge_line() {
  local j="${ASK[judge]:-}" rule="${ASK[judge_rule]:-}" reason="${ASK[judge_reason]:-}"
  local ov="${ASK[judge_override]:-}" live="" what
  [ "${ASK[answered_by]:-}" = judge ] && live=1
  local at="${ASK[assume_at]:-}" assumes=""
  [ -n "$at" ] && [ "${ASK[status]:-}" = pending ] &&
    assumes="assumes \"${ASK[assume_answer]:-}\" at ${at:11:5} unless you reply"
  case "$j" in
    "") printf 'Judge: not judged\n'; return 0 ;;
    human) what=deferred ;;
    take-recommend) if [ -n "$live" ]; then what=answered; else what="${assumes:-would take the recommendation, type not proven}"; fi ;;
    answer:*) if [ -n "$live" ]; then what="answered \"${j#answer:}\""; else what="${assumes:-would answer \"${j#answer:}\", type not proven}"; fi ;;
    *) what="$j" ;;
  esac
  case "$ov" in "" | none) ;; kept) what+=", kept by you" ;; *) what+=", overridden: $ov" ;; esac
  printf 'Judge: %s%s%s\n' "$what" "${rule:+ ($rule)}" "${reason:+ - $reason}"
}

# render_ask <file>: the card, the ask as the human reads it, in the asking session's pane
# (post) and the questions panel (card). Colour only on a terminal or with AGENT_ASK_COLOR=1,
# from the panels' palette; a session's tool output gets plain text.
render_ask() {
  local f="$1" b="" d="" c="" g="" r="" x=""
  load_ask "$f"
  if [ "${AGENT_ASK_COLOR:-}" = 1 ] || { [ -z "${AGENT_ASK_COLOR:-}" ] && [ -t 1 ]; }; then
    b="$C_BOLD" d="$C_DIM" c="$C_INP" g="$C_SEL" r="$C_ERR" x="$C_OFF"
  fi
  local cols="${COLUMNS:-}"; [ -n "$cols" ] || cols="$(tput cols 2>/dev/null || echo 100)"
  [ "$cols" -gt 110 ] && cols=110; [ "$cols" -lt 40 ] && cols=40
  local CARD_WIDTH="$cols"
  local id kind st rec where age opts=() notes=() i n w=0 note ctx
  id="${ASK[id]:-}"; kind="${ASK[kind]:-}"; st="${ASK[status]:-}"
  rec="${ASK[recommend]:-}"; age="$(age_of "${ASK[created]:-}")"
  # One quiet line of where it came from, then the question on its own. The session is left
  # out when it only repeats the project, and the kind only shows when it is not a question.
  where="${ASK[project]:-}"
  local sess; sess="${ASK[session]:-}"
  # An agent session reads as the questions panel row does: slug:N, then the project in full.
  if [[ "$sess" =~ ^(.*-)?agent-([0-9]+)$ ]]; then
    where="$(card_slug "$where"):${BASH_REMATCH[2]}"
    [ "${where%:*}" = "${ASK[project]:-}" ] || where+=" . ${ASK[project]:-}"
  elif [ -n "$sess" ] && [ "$sess" != "$where" ]; then
    where+=" . $sess"
  fi
  [ -n "$age" ] && where+=" . $age ago"
  where+=" . $id"
  local head="asking you" hc="$c"
  [ "$kind" = question ] || { head="$kind - asking you"; hc="$r"; }
  [ "$st" = pending ] || { head="$st"; hc="$d"; }
  [ "$st" = pending ] && [ -n "${ASK[parked_until]:-}" ] && [[ "${ASK[parked_until]}" > "$(now_utc)" ]] &&
    { head="parked until $(date -d "${ASK[parked_until]}" '+%a %b %-d %H:%M')"; hc="$d"; }
  printf '%s%s%s  %s%s%s\n\n' "$b$hc" "$head" "$x" "$d" "$where" "$x"
  printf '%s' "$b"; wrap "" "${ASK[question]:-}"; printf '%s' "$x"
  IFS='|' read -r -a opts <<< "${ASK[options]:-}"
  IFS='|' read -r -a notes <<< "${ASK[option_notes]:-}"
  if [ "${#opts[@]}" -gt 0 ]; then
    echo
    for i in "${!opts[@]}"; do [ "${#opts[i]}" -gt "$w" ] && w="${#opts[i]}"; done
    for i in "${!opts[@]}"; do
      n=$((i + 1)); note="${notes[i]:-}"
      [ "${opts[i]}" = "$rec" ] && note="${note:+$note  }${g}(recommended)${x}"
      # A long meaning wraps under itself, so the numbers and slugs stay a clean column.
      if [ -n "$note" ]; then
        printf '  %s%d%s  %-*s  ' "$b" "$n" "$x" "$w" "${opts[i]}"
        wrap "$(printf '%*s' $((w + 7)) '')" "$note" | sed '1s/^ *//'
      else
        printf '  %s%d%s  %s\n' "$b" "$n" "$x" "${opts[i]}"
      fi
      if [ "${opts[i]}" = "$rec" ] && [ -n "${ASK[recommend_why]:-}" ]; then
        printf '%s' "$g"; wrap "     " "because: ${ASK[recommend_why]}"; printf '%s' "$x"
      fi
    done
  fi
  # The tail, under one blank line: the asker's background, the answer once there is one, and
  # always the judge's verdict last, a deferral included (why it left the ask to you).
  echo
  ctx="${ASK[context]:-}"
  [ -n "$ctx" ] && { printf '%s' "$d"; wrap "     " "$ctx" | sed '1s/^     /why: /'; printf '%s' "$x"; }
  if [ "$st" != pending ]; then
    [ -n "${ASK[answer]:-}" ] && { printf '%s' "$b"; wrap "        " "answer: ${ASK[answer]}" | sed '1s/^ *//'; printf '%s' "$x"; }
  fi
  printf '%s' "$d"; wrap "       " "$(judge_line)" | sed '1s/^ *//'; printf '%s' "$x"
  return 0
}

cmd_list() {
  local key="" want="" since="" undelivered=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --pending)  want=pending; shift ;;
      --undelivered) undelivered=1; shift ;;
      --parked)   want=parked; shift ;;
      --open)     want=open; shift ;;
      --answered) want=answered; shift ;;
      --since)    since="$2"; shift 2 ;;
      --all)      key="--all"; shift ;;
      *)          key="$1"; shift ;;
    esac
  done
  [ -n "$key" ] || key="$(resolve_project)"

  # `--since 7d` -> an ISO cutoff. Ask timestamps are `date +%Y-%m-%dT%H:%M:%S%z`, all
  # written on this host in one TZ, so a lexical compare on the prefix is a date compare.
  local cutoff=""
  if [ -n "$since" ]; then
    cutoff="$(date -d "-${since%d} days" +%Y-%m-%d 2>/dev/null || true)"
  fi

  # tsv: id, project, profile, status, kind, question, options, task, answered_at,
  #      resumed_at, recommend, created, session, closed_at, closed_reason, claude_session,
  #      judge, answered_by, option_notes, context, recommend_why, judge_rule, judge_reason,
  #      answer_note, assume_at, resume, parked_until, delivery, delivery_note, answer,
  #      delivery_answer, previews, audit_of, judge_level  (append new columns at the end only; parked_until is filled only while
  #      the ask is parked, so no reader compares it with the clock)
  # --undelivered adds the answered asks whose delivery has not gone out (queued, delivering) or
  # failed unread, to the rows another filter picks, or alone lists just those.
  # One awk pass over every file: a field per key per file was two forks each, 2.4 s for
  # 368 asks. A key's first `key: ` line wins, as in `field`.
  local files=()
  mapfile -t files < <(ask_files "$key")
  [ "${#files[@]}" -gt 0 ] || return 0
  awk -v want="$want" -v undelivered="$undelivered" -v cutoff="$cutoff" -v now="$(now_utc)" '
    BEGIN {
      n = split("id project profile status kind question options task answered_at resumed_at recommend created session closed_at closed_reason claude_session judge answered_by option_notes context recommend_why judge_rule judge_reason answer_note assume_at resume parked_until delivery delivery_note answer delivery_answer previews audit_of judge_level", K, " ")
    }
    function flush(   i, d, p, row, parked, und) {
      if (cur == "") return
      parked = v["status"] == "pending" && v["parked_until"] > now
      und = undelivered && v["status"] == "answered" && v["delivery"] ~ /^(queued|delivering|failed)$/
      if (!und && undelivered && want == "") return
      if (!und && want == "pending" && (v["status"] != "pending" || parked)) return
      if (!und && want == "parked" && !parked) return
      if (!und && want == "open" && v["status"] != "pending") return
      if (!und && want == "answered" && v["status"] != "answered") return
      if (!parked) v["parked_until"] = ""
      if (cutoff != "" && v["answered_at"] != "") {
        p = index(v["answered_at"], "T"); d = p ? substr(v["answered_at"], 1, p - 1) : v["answered_at"]
        if (d < cutoff) return
      }
      row = v[K[1]]
      for (i = 2; i <= n; i++) row = row "\t" v[K[i]]
      print row
    }
    FILENAME != cur { flush(); cur = FILENAME; split("", v) }
    {
      p = index($0, ": ")
      if (p > 1) { k = substr($0, 1, p - 1); if (!(k in v)) v[k] = substr($0, p + 2) }
    }
    END { flush() }
  ' "${files[@]}"
}

cmd_count() {
  local key="${1:-}"; [ -n "$key" ] || key="$(resolve_project)"
  # --all is the fleet figure: Home's Question count (hub-figure), the one every surface shows,
  # "?" when it cannot be read (ar-4395). One project's count stays its own pending files.
  if [ "$key" = "--all" ]; then
    local n; n="$(hub-figure needs_question 2>/dev/null)"; echo "${n:-?}"; return 0
  fi
  cmd_list "$key" --pending | grep -c . || true
}

cmd_card() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask card <id>" >&2; return 2; }
  local f; f="$(find_ask "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  render_ask "$f"
  answer_route "$f"
  render_story "$f"
}

# cmd_decision <id>: the human's answer on one line for the brief of the item it released: the
# question, the answer and that option's meaning. Nothing for an ask the human has not answered.
cmd_decision() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask decision <id>" >&2; return 2; }
  local f; f="$(find_ask "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  load_ask "$f"
  [ "${ASK[status]:-}" = answered ] || return 0
  case "${ASK[answered_by]:-}" in ""|human) ;; *) return 0 ;; esac
  decision_line "${ASK[answer]:-}"
}

# decision_line <answer said>: the loaded ask's question, the answer and the meaning of the option its
# first word picks, on one line.
decision_line() {
  local pick i meaning="" opts notes
  pick="${1%% *}"; pick="${pick%[.,;:!]}"
  IFS='|' read -r -a opts <<< "${ASK[options]:-}"
  IFS='|' read -r -a notes <<< "${ASK[option_notes]:-}"
  for i in "${!opts[@]}"; do
    [ "${opts[i],,}" = "${pick,,}" ] && meaning="${notes[i]:-}"
  done
  printf '%s Answer: %s%s\n' "${ASK[question]:-}" "$1" "${meaning:+ ($meaning)}"
}

live_sessions() {
  local f pid live=()
  for f in "$HOME"/.claude*/sessions/*.json; do
    pid="${f##*/}"; pid="${pid%.json}"
    [ -d "/proc/$pid" ] && live+=("$f")
  done
  [ "${#live[@]}" -gt 0 ] || return 0
  grep -ho '"sessionId":"[^"]*"' "${live[@]}" | cut -d'"' -f4 | sort -u
}

# answer_route <ask file>: where the answer to a pending ask goes, first match wins: the queue items
# it releases, its resume command, the asking session, a board row. The human reads this on the card.
answer_route() {
  local f="$1" sid held spec items on alive="" who="session gone: "
  load_ask "$f"
  [ "${ASK[status]:-}" = pending ] || return 0
  load_queue_asks
  sid="${ASK[claude_session]:-}"
  if [ -n "$sid" ]; then session_alive "$sid" && alive=1; else who="no session is waiting: "; fi
  held="$(queue_holders "${ASK[id]:-}")"
  if [ -n "$held" ]; then
    while IFS= read -r spec; do
      items="$(awk -F'\t' -v s="$spec" '$2 == s { print $1 }' <<<"$held" | paste -sd, - | sed 's/,/, /g')"
      on="${spec//+/ or }"
      echo "  answer releases: $items${on:+ (on $on)}"
    done < <(cut -f2 <<<"$held" | sort -u)
  elif [ "${ASK[resume]:-}" = "$REOPEN_RESUME" ]; then
    if [ -n "$alive" ]; then echo "  the answer goes to the asking session"
    else echo "  ${who}the answer reopens the session with it"; fi
  elif [ -n "${ASK[resume]:-}" ]; then
    if [ -n "$alive" ] && [[ "${ASK[resume]}" != run:* ]]; then
      echo "  the answer goes to the asking session; \`${ASK[resume]}\` starts only if it has ended"
    elif [ -n "$alive" ]; then
      echo "  the answer goes to the asking session and starts \`${ASK[resume]:-}\`"
    else
      echo "  ${who}the answer starts \`${ASK[resume]:-}\`"
    fi
  elif [ -n "$alive" ]; then
    echo "  the answer goes to the asking session"
  else
    echo "  ${who}the answer becomes a row on the ${ASK[project]:-} board"
  fi
  [ -z "$sid" ] || [ -n "$alive" ] || ! session_resumable "$sid" || echo "  g reopens the session"
}

# render_story <file>: what a panel's card adds under render_ask, one labelled block per line
# of story, each only with data: where the ask came from, the request that started the
# session, the prompt the asking turn answered, the agent's newest words in that turn, and the
# session's nightly telemetry. Each block is capped so the whole card reads on one screen; the
# session (g in the questions panel) holds the rest. post leaves it out of the asking pane's
# copy: that session already holds all of it.
render_story() {
  local f="$1" d="" x="" sid src tele
  load_ask "$f"
  if [ "${AGENT_ASK_COLOR:-}" = 1 ] || { [ -z "${AGENT_ASK_COLOR:-}" ] && [ -t 1 ]; }; then
    d="$C_DIM" x="$C_OFF"
  fi
  local cols="${COLUMNS:-}"; [ -n "$cols" ] || cols="$(tput cols 2>/dev/null || echo 100)"
  [ "$cols" -gt 110 ] && cols=110; [ "$cols" -lt 40 ] && cols=40
  local CARD_WIDTH="$cols"
  sid="${ASK[claude_session]:-}"
  src=""
  [ -n "${ASK[task]:-}" ] && src="queue item ${ASK[task]}"
  [ -n "${ASK[agent]:-}" ] && src+="${src:+, }runner ${ASK[agent]}"
  [ -n "${ASK[session]:-}" ] && src+="${src:+, }tmux ${ASK[session]}"
  if [ -n "$sid" ]; then
    src+="${src:+, }claude ${sid:0:8}"
    if session_alive "$sid"; then src+=" (live)"; else src+=" (ended)"; fi
  fi
  [ -n "$src" ] && echo
  story_line from "$src" 2
  [ -n "$sid" ] || return 0
  # The registry's title names the session. The transcript gives the request (its first typed
  # prompt), the prompt the asking turn answered, and that turn's own words.
  local title="" first="" prompt="" words="" t said
  title="$(session_titles <<<"$sid" | cut -f2)"
  t="$(session_transcript "$sid")"
  if [ -n "$t" ] && command -v agent-panel >/dev/null 2>&1 &&
     said="$(agent-panel said "$t" --around "${ASK[id]:-}" 2>/dev/null)"; then
    first="$(jq -r '.first // ""' <<<"$said")"
    prompt="$(jq -r '.prompt // ""' <<<"$said")"
    words="$(story_words "${ASK[question]:-}" <<<"$said")"
  fi
  [ "$prompt" = "$first" ] && prompt=""
  story_line request "${title:+$title${first:+: }}$first" 3
  story_line "you said" "$prompt" 2
  story_line "it said" "$words" 6
  tele="$(story_telemetry "$sid")"
  story_line telemetry "$tele" 2
  return 0
}

# story_line <label> <text> <max lines>: the dim label, then the text wrapped beside it with a
# hanging indent, blank lines dropped, cut to <max> lines with "..." on the last.
story_line() {
  [ -n "$2" ] || return 0
  local pad="          " w
  w=$(( CARD_WIDTH - ${#pad} )); [ "$w" -lt 20 ] && w=20
  printf '%s%-10s%s' "$d" "$1" "$x"
  wrap "$pad" "$2" | awk -v max="$3" -v w="$w" -v pad="$pad" '
    /^ *$/ { next }
    { n++; if (n <= max) line[n] = $0 }
    END {
      if (n > max) { l = substr(line[max], length(pad) + 1)
                     if (length(l) > w - 4) { l = substr(l, 1, w - 4); sub(/ +[^ ]*$/, "", l) }
                     sub(/ +$/, "", l); line[max] = pad l " ..."; n = max }
      for (i = 1; i <= n; i++) { if (i == 1) sub(/^ +/, "", line[i]); print line[i] }
    }'
}

# story_words <question> < said-json: the newest text block of the asking turn that still says
# something once the card's own parts are gone: the question and the option list under it. Each
# block reads as plain text first (`agent-panel plain`, the panels' one markdown cleaner). The
# newest block is where the session stands now; an older one only when the newest just repeats
# the ask.
story_words() {
  local q="$1" said n i words
  said="$(cat)"
  n="$(jq -r '.said | if type == "array" then length else 0 end' <<<"$said" 2>/dev/null)" || return 0
  for (( i = n - 1; i >= 0; i-- )); do
    words="$(jq -r --argjson i "$i" '.said[$i]' <<<"$said" | agent-panel plain --width 0 | awk -v q="$q" '
      function norm(s) { gsub(/[*_`#>]/, "", s); gsub(/^[ \t]+|[ \t]+$/, "", s); return tolower(s) }
      BEGIN { nq = norm(q) }
      nq != "" && norm($0) == nq { inq = 1; next }
      inq && ($0 ~ /^[ \t]*$/ || $0 ~ /^[ \t]*([0-9]+[.)]|[-*])[ \t]/) { next }
      { inq = 0; print }')"
    [ -n "${words//[[:space:]]/}" ] && { printf '%s\n' "$words"; return 0; }
  done
}

# story_telemetry <sid>: one line from the session's nightly outcome row (agentctl-session-outcomes
# card, which reads that session's rows alone). Friction's terms are its own "why"; the rest is size.
# Nothing when the session has no row yet. No week rank: it needs every session's row, a second of a
# card the panel draws on each move (2026-11-13).
story_telemetry() {
  command -v agentctl-session-outcomes >/dev/null 2>&1 || return 0
  local row
  row="$(agentctl-session-outcomes card "$1" --json 2>/dev/null)" && [ -n "$row" ] || return 0
  jq -r --arg seen "$(age_of "$(jq -r '.observed // ""' <<<"$row")")" "$JQ_MONEY"'
    def dur: if . == null then empty elif . >= 3600 then "\(. / 3600 | floor)h\(. % 3600 / 60 | floor)m"
             else "\(. / 60 | floor)m" end;
    [ "friction \(.friction // 0)"
        + (if (.why // "") != "" then ": \(.why)" else "" end),
      (if .cost_usd then (.cost_usd | money) else empty end),
      (.duration_s | dur),
      (if .prs_merged == null then "PRs unknown"
       else "\(.prs_merged) PRs merged" + (if (.prs_open // 0) > 0 then ", \(.prs_open) open" else "" end) end),
      (if $seen != "" then "seen \($seen) ago" else empty end)
    ] | join(" . ")' <<<"$row"
}

# trace <id> [--json]: one ask's whole record, the Full log behind a card. The timeline (posted,
# judged, armed, disarmed, answered and by whom, overridden, resumed, closed) from the ask file, then the judge's
# call from its calls.jsonl line (agent, model, time, cost, tokens, prompt sha, exit, its raw
# reply) and the call's Langfuse session, where the full prompt and reply are. agent-web's
# Full log reads --json: {id, project, status, question, judge, events: [{at, event, detail}],
# call: <the calls.jsonl line> | null, langfuse: <url> | ""}.
cmd_trace() {
  local id="" json=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      -*) echo "usage: agent-ask trace <id> [--json]" >&2; return 2 ;;
      *) id="$1"; shift ;;
    esac
  done
  [ -n "$id" ] || { echo "usage: agent-ask trace <id> [--json]" >&2; return 2; }
  local f; f="$(find_ask "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  load_ask "$f"
  local cid="${ASK[judge_call]:-}" call="null" sid lf=""
  # Rotated files too (logrotate keeps calls.jsonl.N, the older ones gzipped).
  [ -n "$cid" ] && call="$(zcat -f -- "$AGENTCTL_CALLS"* 2>/dev/null | grep -F "\"id\":\"$cid\"" |
    jq -cn --arg id "$cid" '[inputs | select(.id == $id)] | .[:1][]' 2>/dev/null)"
  [ -n "$call" ] || call="null"
  sid="$(jq -r '.session_id // ""' <<<"$call")"
  [ -n "$sid" ] && lf="$(langfuse_sessions)" && [ -n "$lf" ] && lf+="$sid"
  local doc
  doc="$(jq -cRn --argjson call "$call" --arg lf "$lf" --arg judge "$(judge_line)" '
    [inputs | capture("^(?<k>[a-z_]+): (?<v>.*)$")? | {(.k): .v}] | reverse | add // {} | . as $a
    | def ev($at; $event; $detail): if ($at // "") == "" then empty else {at: $at, event: $event, detail: $detail} end;
    {id: $a.id, project: $a.project, status: $a.status, question: $a.question, judge: $judge,
     events: [
       ev($a.created; "posted"; ["by \([$a.session, $a.agent] | map(select(. // "" != "")) | first // "a headless run")",
                                 ($a.kind | select(. != "question"))] | map(select(. != null)) | join(", ")),
       ev($a.judged_at; "judged"; ($judge | sub("^Judge: "; ""))
         + (if ($a.judge_level // "") == "" then "" else "; level \($a.judge_level)"
              + (if $a.judge_level_raised == "true" then " (raised by a floor name)" else "" end) end)
         + (if $a.judge_human_only == "true" then "; human-only" else "" end)),
       ev($a.assume_at; "armed"; "\($a.assume_answer // "") goes out at this time unless the human replies"),
       ev($a.assume_disarmed; "disarmed"; "the human replied, so \($a.assume_answer // "the answer") is not assumed"),
       ev($a.answered_at; "answered"; "\($a.answer) by \(if ($a.answered_by // "") == "" then "human" else $a.answered_by end)"
                                      + (if ($a.answer_note // "") != "" then " (\($a.answer_note))" else "" end)),
       ev($a.judge_override_at; (if $a.judge_override == "kept" then "kept" else "overridden" end); ($a.judge_override // "") + (if ($a.judge_override_note // "") != "" then " (\($a.judge_override_note))" else "" end)),
       ev($a.delivery_at; ({queued: "queued", delivering: "sending", done: "delivered", failed: "not sent", seen: "not sent"}[$a.delivery // ""] // "delivery");
          ({queued: "waiting for agent-ask deliver", delivering: "agent-ask deliver is running it",
            done: $a.delivery_note, failed: $a.delivery_note,
            seen: "\($a.delivery_note // ""); the human read it"}[$a.delivery // ""] // $a.delivery)),
       ev($a.resumed_at; "resumed"; $a.resume // ""),
       ev($a.closed_at; "closed"; ($a.status // "") + (if ($a.closed_reason // "") != "" then ": \($a.closed_reason)" else "" end))
     ],
     call: $call, langfuse: $lf}' < "$f")" || { echo "agent-ask: could not read $f" >&2; return 1; }
  if [ "$json" = 1 ]; then printf '%s\n' "$doc"; return 0; fi
  local CARD_WIDTH=100
  jq -r '"ask \(.id)  \(.project)  \(.status)", .question, "",
    (.events[] | "  \(.at[5:10]) \(.at[11:19])  \(.event | . + " " * (10 - length))  \(.detail)")' <<<"$doc"
  [ "$call" != null ] || { echo; echo "call      none${cid:+ (judge_call $cid has no line in $AGENTCTL_CALLS)}"; return 0; }
  echo
  jq -r "$JQ_MONEY"'
    "call      " + ([.id, .agent, (."gen_ai.response.model" // ."gen_ai.request.model"),
      (if .duration_ms then "\(.duration_ms / 100 | round / 10)s" else empty end),
      (if .cost_usd then (.cost_usd | money) else empty end),
      (if ."gen_ai.usage.output_tokens" then "\(."gen_ai.usage.input_tokens" // 0) in / \(."gen_ai.usage.output_tokens") out tokens" else empty end),
      (if .prompt_sha then "prompt \(.prompt_sha[0:7])" else empty end),
      "exit \(.exit // "?")"] | map(select(. != null)) | join("  "))' <<<"$call"
  [ -n "$lf" ] && echo "langfuse  $lf"
  [ -n "$lf" ] || { [ -n "$sid" ] && echo "session   $sid (no Langfuse link: SO_LF_URL and SO_LF_PROJECT in nightly-measure.conf)"; }
  local raw; raw="$(jq -r '.raw // ""' <<<"$call")"
  [ -n "$raw" ] && { echo "raw"; wrap "  " "$raw"; }
  return 0
}

# langfuse_sessions: the Langfuse URL a session id is appended to, from the private
# nightly-measure conf (SO_LF_URL, the push's own, and SO_LF_PROJECT); empty when either is
# unset. AGENT_ASK_LANGFUSE_SESSIONS replaces it (tests).
langfuse_sessions() {
  if [ -n "${AGENT_ASK_LANGFUSE_SESSIONS+x}" ]; then printf '%s' "$AGENT_ASK_LANGFUSE_SESSIONS"; return 0; fi
  ( . "${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}/nightly-measure.conf" 2>/dev/null
    [ -n "${SO_LF_URL:-}" ] && [ -n "${SO_LF_PROJECT:-}" ] && printf '%s/project/%s/sessions/' "${SO_LF_URL%/}" "$SO_LF_PROJECT" ) || true
}
