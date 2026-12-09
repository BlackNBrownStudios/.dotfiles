# shellcheck shell=bash
# agent-ask lib/judge.sh: The judge: judge, precedents, standing and batch, routing an ask by known credentials, capabilities and physical tasks, standing orders, and settling or joining asks by verdict.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# answer_picks <ask json lines>: {ask id: option} for each answer to an ask with options that names
# exactly one of them (named_option): the option itself, one with a note ("a (human: ...)", "b: go
# with the recs") or free text typed in a session (its "in session: " stamp dropped). The rest
# carry no label, and a reader treats such an ask as unscorable rather than comparing its text.
answer_picks() {
  ask_store picks < <(jq -r 'select((.answer // "") != "" and (.options // "") != "")
                  | [.id, .options, (.answer | gsub("[\t\n]"; " "))] | @tsv' <<<"$1") |
    jq -Rsc 'split("\n") | map(select(length > 0) | split("\t") | {(.[0]): .[1]}) | add // {}'
}

# precedents <before>: the human's disagreements decided before an ISO time, newest first, capped
# by the setting runner.ask-judge.PRECEDENTS, one line each: an ask they answered with another option than
# the recommendation, or a live answer they overrode. Only earlier ones count, so a re-judged ask
# never reads its own answer. Computed from the ask files, never stored.
cmd_precedents() {
  local before="${1:-}"; [ -n "$before" ] || { echo "usage: agent-ask precedents <before>" >&2; return 2; }
  local asks cap
  cap="$(settings_require runner.ask-judge.PRECEDENTS)" || return 1
  asks="$(judge_ask_docs "$ASKS_ROOT" | jq -c 'select(.status == "answered"
    and (.options // "") != "" and (.recommend // "") != "" and (.kind // "") != "approval")')"
  [ -n "$asks" ] || return 0
  # bounded: a numeric setting
  jq -sr --slurpfile picks <(answer_picks "$asks") --arg before "$before" --argjson cap "$cap" "$JQ_EPOCH"'
    def note($o): . as $a | ($a.options | split("|") | index($o)) as $i
      | (($a.option_notes // "") | split("|")[$i // 99] // "") as $n | if $n == "" then $o else "\($o) (\($n))" end;
    map((.judge_override // "") as $over
      | if $over != "" and $over != "none" and $over != "kept" then
          . + {said: (.assume_answer // .answer), chose: $over, at: .judge_override_at}
        elif .answered_by == "judge" then empty
        elif (.answered_by // "human") == "human" then
          . as $a | ($picks[0][.id] // .answer) as $h
          | select(($a.options | split("|") | index($h)) and ($h | ascii_downcase) != ($a.recommend | ascii_downcase))
          | . + {said: .recommend, chose: $h, at: .answered_at}
        else empty end)
    | map(select((.at | epoch) as $t | $t != null and $t < ($before | epoch)))
    | sort_by(.at | epoch) | reverse | .[:$cap][]
    | "\(.id) (\(.project)): \(.question) | recommended: \(note(.said)) | the human chose: \(note(.chose))"' <<<"$asks"
}

# judge <id>: what the answer judge would do with this ask. Shadow only: it records its call
# and never answers. Runs once per ask. An approval is the human's whatever the verdict says: it is
# scored for its level only (so a levelled one joins the daily Decisions batch, cmd_batch), recorded
# `human` with rule `gate`, and never given a take-recommend, an answer or a join. Every
# outcome is recorded: `judge` is human, take-recommend, answer:<text>, or error when the call
# failed or its reply was not a full score; `judge_rule` is what decided it, `judge_type` the
# kind of question, `judge_met` the criteria that held, `judge_reason` the why, `judge_evidence`
# the quote behind the rule, and `judge_call` the id of the call's calls.jsonl line.
cmd_judge() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask judge <id>" >&2; return 2; }
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  # A pending ask is scored every time: a verdict made under an older policy must not pin it.
  # An answered one keeps the verdict judge-eval scores it on.
  [ "$(field "$f" status)" = pending ] || { echo "agent-ask: $id is $(field "$f" status); only a pending ask is judged" >&2; return 1; }
  local approval=false
  [ "$(field "$f" kind)" != approval ] || approval=true
  ! $approval || ! approval_unscored "$f" || return 0
  # An ask naming the judge's own authority is the human's, judged again too, and so is one that
  # carries set: (ask_sets_words). One that could take the human's work off the queue is judged: only
  # an answer that would is held for them, below.
  local policy floor; policy="$(judge_conf PROMPT "")"
  if floor="$(human_floor "$(ask_text "$f")")" || floor="$(ask_sets_words "$f")"; then
    # shellcheck disable=SC2086 # a word list
    drop_field "$f" $VERDICT_FIELDS
    judge_record "$f" human gate "the ask $floor; not sent to the judge" ""
    return 0
  fi
  # A switched-off judge (runner.ask-judge.ENABLED not yes) makes no call: the verdict the ask already
  # has stands, and nothing is dropped. The two rules above need no call and apply either way.
  if ask_runner_off ask-judge; then
    ! $approval || { approval_judge_off "$f"; return 0; }
    echo "agent-ask: judge is off for $id (runner.ask-judge.ENABLED is not yes); its verdict stands (agentctl enable ask-judge)" >&2
    return "$EX_BUDGET"   # 75, as agentctl-run exits for an off runner
  fi
  # shellcheck disable=SC2086 # a word list
  drop_field "$f" $VERDICT_FIELDS
  local prompt precedents older out wd rc verdict call rule answer cid settled said_in="${AGENT_ASK_SAID:-}"
  # An ask once judged with what the human already said is judged with it on every pass, in one call.
  [ -n "$said_in" ] || [ -z "$(field "$f" judge_human_said)" ] || said_in="$(human_said "$f")"
  precedents="$(cmd_precedents "$(field "$f" created)")" || { judge_record "$f" error "" "the precedents could not be read (runner.ask-judge.PRECEDENTS)" ""; return 1; }
  # What can settle the ask with no human (policy, Settled already): the older asks still waiting,
  # one of which may be this same question.
  older="$(older_asks "$f")"
  # The policy is the agent's PROMPT file; agentctl-run puts it ahead of this input.
  prompt="## The ask

project: $(field "$f" project)
agent: $(field "$f" agent)
task: $(field "$f" task)
question: $(field "$f" question)
context: $(field "$f" context)
options: $(field "$f" options)
option_notes: $(field "$f" option_notes)
recommend: $(field "$f" recommend)
recommend_why: $(field "$f" recommend_why)
${precedents:+
## Past disagreements

$precedents
}${older:+
## Older pending asks

$older
}${said_in:+
## What the human already said

$said_in
}
## Answer

Return the verdict in the structured output."
  # An empty directory: from inside a repo, that repo's Stop hook would answer instead (see
  # fleet-dispatch judge).
  wd=$(mktemp -d)
  cid="$(judge_call_id)"
  # shellcheck disable=SC2086 # the command is a word list by design (overridable in tests)
  out=$(cd "$wd" && AGENTCTL_CALL_ID="$cid" $AGENT_ASK_JUDGE_CMD -p "$prompt" 2>"$wd/err")
  rc=$?
  # A budget stop is no verdict: the ask reads not judged, stays the human's until assume-due's
  # rejudge_missed asks again, and is not an error for judge_errors to count.
  if [ "$rc" = "$EX_BUDGET" ]; then
    rm -rf -- "$wd"
    drop_field "$f" judge judge_reason judged_at
    queue_changed
    echo "agent-ask: judge stopped at its budget for $id" >&2; return "$rc"
  fi
  if [ "$rc" != 0 ]; then
    judge_record "$f" error "" "call failed (exit $rc): $(head -c 200 "$wd/err")" "$cid"
    rm -rf -- "$wd"
    echo "agent-ask: judge call failed for $id" >&2; return 1
  fi
  rm -rf -- "$wd"
  # The reply is the schema's one object (SCHEMA in the agent's conf); anything else is an error.
  verdict=$(judge_derive <<<"$out")
  if [ -z "$verdict" ]; then
    judge_record "$f" error "" "the reply had no verdict: ${out:0:200}" "$cid"
    echo "agent-ask: no judge verdict for $id" >&2; return 1
  fi
  rule=$(jq -r .rule <<<"$verdict"); answer=$(jq -r .answer <<<"$verdict")
  call=human
  # An approval is never answered: only its level is kept, under the gate rule judge-eval leaves out.
  if $approval; then rule=gate
  elif [ "$(jq -r .answerable <<<"$verdict")" = true ]; then
    if [ -n "$answer" ]; then call="answer:$(oneline "$answer")"
    elif [ -n "$(field "$f" recommend)" ]; then call=take-recommend
    else rule=grounded   # nothing to take: no recommendation and no answer of its own
    fi
  fi
  # The answer the call would give, held for the human when it takes their work off the queue (ar-5962).
  # judge_held_answer names it, so an agent may still give an answer that drops nothing (agent_refused).
  local given="${call#answer:}" held=()
  [ "$call" != take-recommend ] || given="$(field "$f" recommend)"
  if [ "$call" != human ] && floor="$(human_cancel "$f" "$given")"; then
    call=human rule=gate held=(judge_held_answer "$(oneline "$given")")
    verdict="$(jq -c --arg r "its answer $given could take $floor off the queue, work the human asked for" '.reason = $r' <<<"$verdict")"
  fi
  local fields=("${held[@]}" judge_type "$(oneline "$(jq -r .type <<<"$verdict")")" judge_met "$(oneline "$(jq -r .met <<<"$verdict")")"
    judge_evidence "$(oneline "$(jq -r .evidence <<<"$verdict")")")
  # The level: the judge's widest rating, raised to fleet by a policy floor name.
  # judge_level_raised says a floor raised it, which judge-eval counts per cell. judge_human_only
  # is the human-stop flag beside it (external, or not reversible), never a level.
  local level lev_ev floor raised=false ho=()
  level=$(jq -r .level <<<"$verdict"); lev_ev=$(jq -r .level_evidence <<<"$verdict")
  if [ "$level" = self ] || [ "$level" = repo ]; then
    floor="$(judge_floor_hit "$policy" "$(ask_text "$f")" "Fleet floor")" &&
      { level=fleet; lev_ev="the ask names $floor"; raised=true; }
  fi
  [ "$(jq -r .human_only <<<"$verdict")" = true ] &&
    ho=(judge_human_only true judge_human_only_evidence "$(oneline "$(jq -r .human_only_evidence <<<"$verdict")")")
  fields+=(judge_level "$level" judge_level_evidence "$(oneline "$lev_ev")" judge_level_raised "$raised" "${ho[@]}")
  settled=$(jq -r .settled_by <<<"$verdict")
  ! $approval || settled=""
  [ -z "$settled" ] || fields+=(judge_settled_by "$(oneline "$settled")")
  [ -z "$said_in" ] && [ -z "$(field "$f" judge_human_said)" ] || fields+=(judge_human_said "${said_in:+$(grep -c '^- ' <<<"$said_in") lines}")
  local reason; reason="$(jq -r .reason <<<"$verdict")"
  ! $approval || reason="an approval is the human's by rule; scored for its level only: $reason"
  judge_record "$f" "$call" "$rule" "$reason" "$cid" "${fields[@]}"
  # A human fact the human may already have told: judged once more with what mem0 and the
  # project's lessons hold on it. The second verdict replaces the first; a second call that fails,
  # or that the guard ends (judge_guarded), leaves the first as it was ($f.first).
  if ! $approval && [ -z "$said_in" ] && [ "$call" = human ] && [ "$(jq -r .type <<<"$verdict")" = human_fact ]; then
    local said
    said="$(human_said "$f")"
    [ -n "$said" ] || return 0
    verdict_save "$f"
    AGENT_ASK_SAID="$said" cmd_judge "$id" || { [ "$(field "$f" status)" != pending ] || verdict_restore "$f"; }
    rm -f -- "$f.first"
  fi
  return 0
}

# approval_unscored <file>: succeeds, with the verdict recorded, when an approval needs no model call. Its
# text does not change, so a level once scored stands (no call per sweep), and a runner's own promotion ask
# (judge-eval: the judge's authority) is never levelled, whatever the policy's floor list says.
approval_unscored() {
  local f="$1"
  [ -z "$(field "$f" judge_level)" ] || return 0
  [ "$(field "$f" agent)" = judge-eval ] || return 1
  # shellcheck disable=SC2086 # a word list
  drop_field "$f" $VERDICT_FIELDS
  judge_record "$f" human gate "an approval is the human's by rule; the judge's own authority is not levelled" ""
}

# approval_judge_off <file>: with the judge off an approval keeps the verdict it has, its level too; one
# never judged is recorded human with no level.
approval_judge_off() {
  [ -n "$(field "$1" judge)" ] ||
    judge_record "$1" human gate "an approval is the human's by rule; the judge is off, so it has no level" ""
}

# human_said <file>: what mem0 and the ask's project lessons already hold on its question, one
# `- <source>: <text>` line each; nothing when neither has a hit or neither can be read.
human_said() {
  local q lf
  q="$(field "$1" question) $(field "$1" context)"
  {
    if [ -n "${AGENT_ASK_MEM0_CMD:-}" ]; then
      # shellcheck disable=SC2086 # a word list, like AGENT_ASK_JUDGE_CMD
      $AGENT_ASK_MEM0_CMD "$q"
    elif mem0_load >/dev/null 2>&1; then
      MEM0_TRIES=1 MEM0_TIMEOUT=5 mem0_search "$q" 3   # inside the judge's guard: one short try
    fi 2>/dev/null | sed '/^$/d; s/^/- mem0: /'
    # pick heads its hits with a "## Lessons" line; only the "- " rows are lessons.
    lf="$AGENT_ASK_LESSONS_DIR/$(field "$1" project).md"
    # shellcheck disable=SC2086 # a word list
    [ ! -r "$lf" ] || $AGENT_ASK_LESSONS_CMD pick -n 3 --matched "$lf" "$q" 2>/dev/null | sed -n 's/^- *\(..*\)/- lesson: \1/p'
  } | cut -c1-300 | awk 'NR<=8'
}

# held_credential <text>: when the text names a credential we hold, print what to do instead and
# succeed. A service we run is a row of home-config's credentials table (its first table, the
# Service cell's first word, whole-word and case-blind), and the mint is its Admin path cell. An
# rbw item is named whole, and only a specific name (one with a - . / _ or a digit) counts, so a
# bare vendor word such as github never stands for one. rbw is asked whether it is unlocked first,
# so post never opens an unlock prompt. Returns 0 when held, 1 when both checks looked and found
# none, 2 when one could not look (the doc unreadable, the vault locked or absent, or `rbw list`
# failed): an unseen credential is neither held nor free, so a caller that routes it to the human
# acts on 1 alone (credential_unheld).
held_credential() {
  local text="$1" svc admin name list unseen=1
  if [ -r "$AGENT_ASK_CREDENTIALS_DOC" ]; then
    unseen=0
  else
    echo "agent-ask post: $AGENT_ASK_CREDENTIALS_DOC unreadable; no service we run is checked, and a credential ask is not routed to a row (HOME_CONFIG)" >&2
  fi
  if [ -r "$AGENT_ASK_CREDENTIALS_DOC" ]; then
    while IFS=$'\t' read -r svc admin; do
      [ -n "$svc" ] && grep -qiwF -- "$svc" <<<"$text" || continue
      printf 'a credential for %s, a service we run: mint a scoped one through its admin path (%s), see home-config docs/credentials.md\n' "$svc" "$admin"
      return 0
    done < <(awk -F'|' '
      /^## / { exit }
      /^\|/ && $2 !~ /^[ -]*Service[ ]*$/ && $2 !~ /^[- ]+$/ {
        svc = $2; gsub(/`/, "", svc); sub(/^ +/, "", svc); split(svc, w, /[ :(]/)
        adm = $3; gsub(/`/, "", adm); gsub(/^ +| +$/, "", adm)
        print w[1] "\t" substr(adm, 1, 200)
      }' "$AGENT_ASK_CREDENTIALS_DOC")
  fi
  # shellcheck disable=SC2086 # a word list
  timeout 5 $AGENT_ASK_RBW_CMD unlocked >/dev/null 2>&1 || return 2
  # shellcheck disable=SC2086 # a word list
  list="$(timeout 5 $AGENT_ASK_RBW_CMD list 2>/dev/null)" || return 2
  while IFS= read -r name; do
    [[ "$name" =~ [-./_0-9] && ${#name} -ge 4 ]] || continue
    grep -qiwF -- "$name" <<<"$text" || continue
    printf 'a credential we hold in rbw: rbw get %s\n' "$name"
    return 0
  done <<<"$list"
  return $((1 + unseen))
}

# credential_unheld <text>: both checks of held_credential looked and none holds the credential.
credential_unheld() {
  local rc=0
  held_credential "$1" >/dev/null 2>&1 || rc=$?
  [ "$rc" -eq 1 ]
}

# post_settle <file> <kind> <extra> <wait>: what settles a judged ask before any answer of the
# judge's own. An older ask on the same question settles it, and a joined ask prints the one it
# joined, as a shared blocker does; then a knowledge route (route_knowledge). Returns 10 when
# neither settled it and post goes on, else the status post returns.
post_settle() {
  local f="$1" settled rc=0
  settled="$(settle_by_verdict "$f")" || settled=""
  if [[ "$settled" == joined\ * ]]; then
    joined_reply "$(ask_file "${settled#joined }")" "This question" "the same question" "$4"
    return
  fi
  route_knowledge "$f" "$2" "$3" || rc=$?
  [ "$rc" -eq 1 ] || return "$rc"
  standing_settle "$f" "$3" "$4" || return 10
}

# route_knowledge <file> <kind> <extra>: route a judged knowledge ask away from the human. Returns
# 2 (the ask cancelled, what was filed or minted on stderr, nothing on stdout, which is an ask id
# for every other post) for a credential we hold, an action ask that names no human-only capability
# key, or an action (a physical one, or a credential both checks looked at and found unheld: a sheet
# row, route_physical), 1 when the ask is not routed. Only a question is routed: a gate or approval
# (kind) is the asker's own stop, and an audit reviews an answer, so each needs the ask. <extra> is
# non-empty for a blocker ask shared by the sessions it stops or a resume run on the answer: such an
# action routes too (the hold carries the ask, route_physical), but is never refused, as sweep
# refuses nothing (action_routable): a blocker or resume names work the refusal would strand.
route_knowledge() {
  local f="$1" held type keys held_rc=0
  [ "$2" = question ] && [ -z "$(field "$f" audit_of)" ] || return 1
  if [ -n "$3" ]; then
    action_routable "$f" && route_physical "$f" post && return 2
    return 1
  fi
  type="$(field "$f" judge_type)"
  case "$type" in
    credential_or_account)
      # The question only: the context of an ask for an outside account often names a
      # service we run, and a refusal there would keep the real ask from the human.
      held="$(held_credential "$(field "$f" question)")" || held_rc=$?
      if [ "$held_rc" -eq 0 ]; then
        # A held credential is never a human row: when the close fails the ask stays as it is.
        close_ask cancelled "$(field "$f" id)" "refused at post: $held" 2>/dev/null || return 1
        echo "agent-ask post: no ask filed: this asks for $held. If the credential you need is another service's, name only that one in the ask." >&2
        return 2
      fi ;;
  esac
  case "$type" in
    credential_or_account | human_physical_action)
      keys="$(capability_keys "$AGENT_ASK_CAPABILITIES_DOC")"
      if held="$(capability_unkeyed "$f" "$keys")" &&
          close_ask cancelled "$(field "$f" id)" "refused at post: $held" 2>/dev/null; then
        echo "agent-ask post: no ask filed: $held. Any action outside the human-only table of $AGENT_ASK_CAPABILITIES_DOC is yours: do it by the tool its agent table names. One inside it is asked with a line of its own in --context, after the plain-words first line: capability: <key>, one of: $(paste -sd' ' <<<"$keys")." >&2
        return 2
      fi ;;
  esac
  case "$type" in
    human_physical_action) route_physical "$f" post && return 2 ;;
    # A credential no check could see is not known unheld, so only one both checks cleared is routed.
    credential_or_account) [ "$held_rc" -eq 1 ] && route_physical "$f" post && return 2 ;;
  esac
  return 1
}

# action_routable <file>: the ask is an action the human must do that no check refuses: a physical
# one, or a credential both checks looked at and found unheld (credential_unheld), named by a
# human-only capability key. Refuses nothing: an unkeyed action, a held credential or one no check
# could see (held_credential rc 2) leave the ask as it is.
action_routable() {
  local keys
  case "$(field "$1" judge_type)" in
    human_physical_action) ;;
    credential_or_account) credential_unheld "$(field "$1" question)" || return 1 ;;
    *) return 1 ;;
  esac
  keys="$(capability_keys "$AGENT_ASK_CAPABILITIES_DOC")"
  ! capability_unkeyed "$1" "$keys" >/dev/null 2>&1
}

# reroute_action <file>: the same route for a pending action ask that post left with the human (the
# hold or the row failed, the judge ran after post, or the type changed on a later judgment): sweep
# and rejudge call it. A question that is no audit only, as at post, one no queue item waits on (its
# answer releases that work, so the ask stays) and one no live session asked (it may be waiting on
# the ask). It refuses nothing (action_routable), and an unreadable queue leaves the ask as it is,
# since no asker is at the other end of a refusal. Succeeds when the ask was routed.
reroute_action() {
  local f="$1"
  [ "$(field "$f" status)" = pending ] && ! is_parked "$f" || return 1
  [ "$(field "$f" kind)" = question ] && [ -z "$(field "$f" audit_of)" ] || return 1
  case "$(field "$f" judge_type)" in human_physical_action | credential_or_account) ;; *) return 1 ;; esac
  # A live asker may be waiting on this ask (post --wait), and a sweep cannot hand it the hold name.
  local sid
  while IFS= read -r sid; do [ -z "$(live_row "$sid")" ] || return 1; done < <(ask_sessions "$f")
  load_queue_asks
  [ -n "${QUEUE_READ:-}" ] && ! queue_waits "$(field "$f" id)" || return 1
  action_routable "$f" || return 1
  route_physical "$f" sweep
}

# capability_unkeyed <file> <keys>: when the ask's context names none of <keys> (the human-only
# keys, one per line) as `capability: <key>`, print why and succeed. Any such token that is a key
# passes, so prose that says "capability:" before the key line cannot hide it. No keys (the doc
# unreadable or moved) is no refusal, said on stderr, so a moved doc cannot keep a human-only ask
# from the human.
capability_unkeyed() {
  local named key
  if [ -z "$2" ]; then
    echo "agent-ask post: no human-only keys read from $AGENT_ASK_CAPABILITIES_DOC; no action ask is checked" >&2
    return 1
  fi
  named="$(field "$1" context | grep -oE '(^|[^A-Za-z0-9_-])capability: *[A-Za-z0-9-]+' | sed 's/^.*capability: *//')"
  if [ -z "$named" ]; then
    echo 'an action ask with no capability: line'
    return 0
  fi
  while IFS= read -r key; do
    grep -qxF -- "$key" <<<"$2" && return 1
  done <<<"$named"
  printf 'capability %s is no key of the human-only table\n' "$(head -n1 <<<"$named")"
}

# route_physical <file> <when>: an action is no decision, so the pending ask becomes a `run(` row at
# `#high` on the project's human sheet, which Needs you counts under To do (a `chore(` row with no
# priority was never counted), and a resource hold `human-<id>` the waiting work checks (agent-hold
# check), and is cancelled "routed at <when>" (post or sweep), its `routed_hold:` naming the hold.
# An ask with a resume or a blocker has work to start on the answer, so its hold carries it (`set
# --ask`): the release answers it `done` (agent-ask released), which runs the resume and tells each
# session on the blocker, and a later post on that blocker joins it (blocker_ask). Prints what was
# filed on stderr, nothing on stdout. The sheet is ask_board's (dotfiles -> agent-runtime). Fails,
# filing no hold, when `notes ptask add` refuses the row (any exit but 0 or 4), and the ask stays the human's.
# The row's `agent-hold release <hold>)` is what `agent-hold aged` reads to tell the hold is open work.
# The same action already routed to the same sheet, its hold still standing, is joined instead
# (open_action_hold): the ask is cancelled naming that hold and no second hold or row is filed. Why:
# reposts of one action left 40 holds and 20 rows for one keyboard test (2026-12-08). An ask with a
# resume or a blocker never joins, as the open hold cannot carry a second ask to answer. A row the
# sheet already holds for the action, whose hold is gone or whose words differ, is joined too
# (join_open_row, from notes' exit 3 twin refusal): one action is one row (ar-8393).
route_physical() {
  local f="$1" when="${2:-post}" id project profile board q hold row rid rc=0 carry=() then="" err twin
  id="$(field "$f" id)"; project="$(field "$f" project)"; profile="$(field "$f" profile)"
  board="$(ask_board "$project")"
  q="$(board_text "$(field "$f" question)")"
  if [ -n "$(field "$f" resume)$(field "$f" blocker)" ]; then
    carry=(--ask "$id")
    then=" Its release answers ask $id done, which runs its resume and tells each session on it."
  elif hold="$(open_action_hold "$q" "$board")"; then
    if ! fm_set "$f" routed_hold "$hold" ||
        ! close_ask cancelled "$id" "routed at $when: an action, not a decision, already on the $board sheet: joined hold $hold" 2>/dev/null; then
      echo "agent-ask $when: an action already held as $hold, but the ask could not be closed; it stays with the human" >&2
      return 1
    fi
    echo "agent-ask $when: no ask filed: this action is already on the $board sheet for the human, so no second row or hold was filed. Work that needs it waits on 'agent-hold check $hold', released when the human has done it." >&2
    return 0
  fi
  hold="human-$id"
  # The hold first: work waits on it, and a row the human could not tie to a hold would be a
  # second copy of the ask. A row that fails takes the hold back.
  # shellcheck disable=SC2086 # a word list
  if ! $AGENT_ASK_HOLD_CMD set "$hold" --kind resource --by agent-ask "${carry[@]}" \
      "the human must: $q (agent-ask $id, a row on the $board sheet); release when done" >/dev/null 2>&1; then
    echo "agent-ask $when: an action, but hold $hold could not be set; the ask stays with the human" >&2
    return 1
  fi
  err="$(mktemp)"
  row="$(notes ptask ${profile:+--profile "$profile"} "$board" add "run($project): $q (agent-ask $id; when done: agent-hold release $hold) #high" 2>"$err")" || rc=$?
  twin="$(cat "$err" 2>/dev/null)"; rm -f "$err"
  # 3: an open row of the sheet already names the action (notes' own twin check), so the ask joins it.
  if [ "$rc" = 3 ] && join_open_row "$f" "$when" "$hold" "$board" "$q" "$twin"; then
    return 0
  fi
  # 4: the sheet row waits in the outbox for inbox-triage; the hold stands and the ask is routed all the same.
  if [ "$rc" != 0 ] && [ "$rc" != 4 ]; then
    # shellcheck disable=SC2086 # a word list
    $AGENT_ASK_HOLD_CMD release "$hold" >/dev/null 2>&1 || true
    echo "agent-ask $when: an action, but no row could be added to the $board sheet; the ask stays with the human" >&2
    return 1
  fi
  rid="$(sed -n '/<!-- id:/{s/.*<!-- id:\([^ ]*\) -->.*/\1/p;q;}' <<<"$row")"
  [ "$rc" != 4 ] || rid="(in the outbox for the $board sheet)"
  # routed_hold first: it is inert on a pending ask (is_routed), and an ask cancelled without it
  # would be one no release answers.
  if ! fm_set "$f" routed_hold "$hold" ||
      ! close_ask cancelled "$id" "routed at $when: an action, not a decision: sheet row ${rid:-on $board}, hold $hold" 2>/dev/null; then
    # shellcheck disable=SC2086 # a word list
    $AGENT_ASK_HOLD_CMD release "$hold" >/dev/null 2>&1 || true
    echo "agent-ask $when: sheet row ${rid:-on $board} filed, but the ask could not be closed; it stays with the human" >&2
    return 1
  fi
  echo "agent-ask $when: no ask filed: this is an action for the human to do, not a decision. Filed sheet row ${rid:-on $board} and hold $hold; work that needs it waits on 'agent-hold check $hold', released when the human has done it.$then" >&2
}

# join_open_row <file> <when> <new hold> <board> <question> <twin>: `notes ptask add` refused the row
# route_physical was filing (exit 3) because an open row on the sheet already names the action, and
# <twin> is what it said on stderr: that row, whose `agent-hold release human-<old id>` names its
# hold, and whose text carries this ask's own words (a near twin of other words is no
# join). The new hold is taken back, the old one is set again when it no longer stands (the row is open,
# so the human has not done the action), and the ask is cancelled naming it: no second row, and no
# pending ask left beside the row. Fails, leaving the ask for the caller's own failure path, when the
# twin names no hold (a row the human or triage wrote), the hold cannot be set, or the ask cannot be closed.
# Why: a twin refused the row and the ask then stayed pending beside it, a second Needs you item for
# one action (ar-8393).
join_open_row() {
  local f="$1" when="$2" new="$3" board="$4" q="$5" twin="$6" old
  old="$(sed -n '/agent-hold release human-/{s/.*agent-hold release \(human-[A-Za-z0-9_-]*\)).*/\1/p;q;}' <<<"$twin")"
  [ -n "$old" ] && [ "$old" != "$new" ] && [[ "$twin" == *"$q"* ]] || return 1
  if ! hold_stands "$old"; then
    # shellcheck disable=SC2086 # a word list
    $AGENT_ASK_HOLD_CMD set "$old" --kind resource --by agent-ask \
      "the human must: $q (agent-ask ${old#human-}, a row on the $board sheet); release when done" >/dev/null 2>&1 || return 1
  fi
  # shellcheck disable=SC2086 # a word list
  $AGENT_ASK_HOLD_CMD release "$new" >/dev/null 2>&1 || true
  if ! fm_set "$f" routed_hold "$old" ||
      ! close_ask cancelled "$(field "$f" id)" "routed at $when: an action, not a decision, already on the $board sheet: joined row and hold $old" 2>/dev/null; then
    echo "agent-ask $when: an action already on the $board sheet as $old, but the ask could not be closed; it stays with the human" >&2
    return 1
  fi
  echo "agent-ask $when: no ask filed: this action is already on the $board sheet for the human, so no second row or hold was filed. Work that needs it waits on 'agent-hold check $old', released when the human has done it." >&2
}

# open_action_hold <question> <board>: print the oldest standing hold route_physical set for the
# same question (board_text) on the same sheet, read from its reason: the question squeezed as
# agent-hold set's `oneline` stores it, then ` (agent-ask <id>, a row on the <board> sheet); release
# when done` exactly. The strings reach awk through ENVIRON, since -v would expand a backslash in the
# question. Fails when none stands or `agent-hold list` fails.
open_action_hold() {
  # shellcheck disable=SC2086 # a word list
  $AGENT_ASK_HOLD_CMD list --kind resource 2>/dev/null |
    OAH_PRE="the human must: $(oneline "$1") (agent-ask " OAH_POST=", a row on the $2 sheet); release when done" \
    awk -F'\t' '
      $1 ~ /^human-/ && $3 == "agent-ask" && index($4, ENVIRON["OAH_PRE"]) == 1 {
        rest = substr($4, length(ENVIRON["OAH_PRE"]) + 1)
        sub(/ \(granted: [^)]*\)$/, "", rest)
        n = index(rest, ENVIRON["OAH_POST"])
        if (n > 1 && substr(rest, n) == ENVIRON["OAH_POST"] && substr(rest, 1, n - 1) ~ /^[A-Za-z0-9_-]+$/) print $2 "\t" $1
      }' |
    sort | awk -F'\t' 'NR == 1 { print $2; found = 1 } END { exit !found }'
}

# is_routed <file>: the ask was routed to the human's sheet (route_physical): cancelled, its
# `routed_hold:` naming the hold.
is_routed() { [ "$(field "$1" status)" = cancelled ] && [ -n "$(field "$1" routed_hold)" ]; }

# hold_stands <hold>: agent-hold check reads it held (exit 1); free or unreadable reads as not.
hold_stands() {
  local rc=0
  # shellcheck disable=SC2086 # a word list
  $AGENT_ASK_HOLD_CMD check --no-caller "$1" >/dev/null 2>&1 || rc=$?
  [ "$rc" = 1 ]
}

# hold_free <hold>: agent-hold check reads it free (exit 0); held or unreadable reads as not.
hold_free() {
  # shellcheck disable=SC2086 # a word list
  $AGENT_ASK_HOLD_CMD check --no-caller "$1" >/dev/null 2>&1
}

# routed_hold_stands <file>: the ask was routed and its hold is still set, so the human has not done
# the action yet.
routed_hold_stands() { is_routed "$1" && hold_stands "$(field "$1" routed_hold)"; }

ask_shape() { jq -Rrn "$JQ_SHAPE"'input | shape' <<<"$1"; }

# standing_orders: the rows of standing-orders.conf, `<project>/<kind>/<shape>=<answer>` a line, comments
# and blanks dropped. A plain file, not ask-judge.conf (which is sourced): a shape holds quotes and `$`.
standing_orders() { sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//; /^(#|$)/d' "$AGENT_ASK_STANDING_FILE" 2>/dev/null; }

# standing_order_for <file>: the standing-orders.conf row that settles this ask, `<row key><TAB><answer>`,
# or fail. The human accepted each row as a proposal, so it is their word for that shape. It never settles an ask that has a resume of its
# own (the answer starts work: a post to send), an audit, one at the human floor, one the judge sent
# to the human as critical, or one whose answer is not among its options.
standing_order_for() {
  local f="$1" kind key row ans opt orders
  orders="$(standing_orders)"
  [ -n "$orders" ] || return 1
  kind="$(field "$f" kind)"
  case "$kind" in question|gate|approval) ;; *) return 1 ;; esac
  [ -z "$(field "$f" audit_of)" ] && [ -z "$(field "$f" resume)" ] || return 1
  [ "$(field "$f" judge_level)" != critical ] && [ "$(field "$f" judge_human_only)" != true ] || return 1
  case "$(field "$f" judge_rule)" in external|knowledge) return 1 ;; esac
  ! human_floor "$(ask_text "$f")" >/dev/null && ! ask_sets_words "$f" >/dev/null || return 1
  key="$(field "$f" project)/$kind/$(ask_shape "$(field "$f" question)")"
  while IFS= read -r row; do
    [ "${row%=*}" = "$key" ] || continue
    ans="${row##*=}"
    [ -n "$ans" ] || return 1
    if [ -n "$(field "$f" options)" ]; then
      opt="$(tr '|' '\n' <<<"$(field "$f" options)" | grep -ixF -m1 -- "$ans")" || return 1
      ans="$opt"
    fi
    ! human_cancel "$f" "$ans" >/dev/null || return 1
    printf '%s\t%s\n' "$key" "$ans"
    return 0
  done <<<"$orders"
  return 1
}

# standing_settle <file> <extra> <wait>: answer a freshly judged ask by its standing order, as a live
# judge answer is at post (answer_live): recorded `answered_by: judge` with `standing_order:` naming
# the row, and told to the asker on stderr. <extra> is non-empty for a blocker or resume ask, which
# needs the human. Fails, changing nothing, when no order settles it.
standing_settle() {
  local f="$1" row ans key
  [ -z "$2" ] || return 1
  row="$(standing_order_for "$f")" || return 1
  key="${row%%$'\t'*}"; ans="${row#*$'\t'}"
  record_answer "$f" judge "$ans" standing_order "$key" || return 1
  told_at_post "$f" "Answered by a standing order ($key): $ans. The human accepted it after answering the same way every time; they can override in this session."
  if [ "$3" -eq 1 ]; then field "$f" answer; else field "$f" id; fi
}

# cmd_standing [--propose]: the ask shapes the human answered the same way the last STANDING_BAR times
# within STANDING_DAYS, none already a standing-orders.conf row: `<project><TAB><kind><TAB><shape><TAB>
# <answer><TAB><n><TAB><ids>`. Only the human's own answers count (never the judge's or an agent's),
# of asks with no resume or audit of their own, and an option answer counts by the option it names.
# The floor and level checks of standing_order_for run at post, on the ask itself. --propose files each as one agent-propose, verb queue, so accepting it queues the row's PR
# and rejecting it is remembered: nothing is added to the conf without the human's accept.
cmd_standing() {
  local propose="" asks rows project kind shape answer n ids key title row
  case "${1:-}" in --propose) propose=1 ;; '') ;; *) echo "usage: agent-ask standing [--propose]" >&2; return 2 ;; esac
  asks="$(judge_ask_docs "$ASKS_ROOT" | jq -c 'select(.status == "answered"
    and ((.answered_by // "") | IN("", "human")) and ((.kind // "") | IN("question", "gate", "approval"))
    and (.audit_of // "") == "" and (.resume // "") == "" and (.answer // "") != "")')"
  [ -n "$asks" ] || return 0
  # bounded: a numeric setting
  rows="$(jq -sr --slurpfile picks <(answer_picks "$asks") --argjson bar "$(judge_conf STANDING_BAR 3)" \
      --argjson days "$(judge_conf STANDING_DAYS 60)" --arg orders "$(standing_orders)" \
      "$JQ_EPOCH$JQ_SHAPE"'
    ($orders | split("\n") | map(sub("=[^=]*$"; ""))) as $have
    | map(select((.answered_at | epoch) as $t | $t != null and $t >= (now - $days * 86400))
        | . + {pick: $picks[0][.id], shape: (.question | shape)}
        | select(.pick != null))
    | group_by([.project, .kind, .shape])[]
    | sort_by(.answered_at | epoch) | .[-$bar:] as $last
    | select(length >= $bar and ($last | map(.pick | ascii_downcase) | unique | length) == 1)
    | select("\(.[0].project)/\(.[0].kind)/\(.[0].shape)" as $k | any($have[]; . == $k) | not)
    | [.[0].project, .[0].kind, .[0].shape, $last[-1].pick, ($last | length), ($last | map(.id) | join(","))] | @tsv' <<<"$asks")" || return 1
  while IFS=$'\t' read -r project kind shape answer n ids; do
    [ -n "$project" ] || continue
    if [ -z "$propose" ]; then printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$project" "$kind" "$shape" "$answer" "$n" "$ids"; continue; fi
    key="standing/$project/$kind/$(printf '%s' "$shape" | sha256sum | cut -c1-12)"
    row="$project/$kind/$shape=$answer"
    title="Standing order: answer '$answer' to $project $kind asks like '$shape'"
    # The queue project is the one that owns the conf, not the ask's. A repeat is the open or the
    # decided proposal (a rejected shape is not proposed again); a cap hit is retried at the next hourly pass.
    $AGENT_ASK_PROPOSE_CMD add --stream standing-orders --project agent-runtime --verb queue --key "$key" \
      --why "The human answered the same way $n times running (asks $ids). Accepting queues one PR adding the row to standing-orders.conf in the private repo; later asks of this shape then settle with '$answer' at post, never one with a resume of its own, a critical one or one at the human floor. Delete the row to undo." \
      --evidence "$ids" \
      --arg "feat(asks): add the standing order \`$row\` to standing-orders.conf in the private repo, .config/agentctl/agents (the human accepted it after $n same answers: asks $ids) #size/s" \
      "$title" >/dev/null || echo "agent-ask standing: could not file the proposal for '$project/$kind/$shape'" >&2
  done <<<"$rows"
}

# standing_pass: cmd_standing --propose at most once an hour, from each assume-due pass. It reads every
# ask file, so a pass each minute would repeat that read for nothing new: precedents grow by answers.
standing_pass() {
  find "$AGENT_ASK_STANDING_STAMP" -mmin -60 2>/dev/null | grep -q . && return 0
  mkdir -p "$(dirname "$AGENT_ASK_STANDING_STAMP")" 2>/dev/null && : > "$AGENT_ASK_STANDING_STAMP" || return 0
  cmd_standing --propose || true
}

# cmd_batch [--take]: the daily Decisions batch, the asks the briefing lists once a day with the
# recommendation picked (hub-core briefing.rs `decisions`). A batchable ask is a pending question or
# gate or approval the judge levelled below critical (self, repo or fleet): an ask with no level and a
# critical one stay in Needs you and page, since nothing proves they can wait a day. An approval is
# listed but never answered by the judge: it is still the human's, only batched.
#   agent-ask batch           the once-a-day pass (agentctl-briefing, before its reader): park each ask
#                             the last batch listed that is still pending, for its PARK_DAYS (the days
#                             park.conf gives for its item's priority), never answering it, then list
#                             today's batch and keep it. A second call the same day prints the same batch.
#                             The batch parks an ask once (`batch_parked:`, kept for the ask's life:
#                             no park, unpark or returned answer drops it): back from that park, it is
#                             listed each day until it is answered or closed.
#   agent-ask batch --take    answer each ask of the batch still pending with its recommendation, as the
#                             one reply the human gives; one with no recommendation, and every approval
#                             (answered by name, never in bulk), is left for its card.
#                             An agent session answers as agent, so what only the human may answer stays pending.
# Output: the batch, one `<id>\t<project>\t<recommend>\t<question>` row each.
cmd_batch() {
  local today id rec f tmp
  today="$(date +%F)"
  case "${1:-}" in
    --take)
      while IFS= read -r id; do
        [ -n "$id" ] || continue
        f="$(ask_file "$id")"
        [ -n "$f" ] && [ "$(field "$f" status)" = pending ] || continue
        # An approval is batched, never taken in bulk: it is answered by naming it.
        if [ "$(field "$f" kind)" = approval ]; then echo "agent-ask batch: $id is an approval; answer it by name" >&2; continue; fi
        rec="$(field "$f" recommend)"
        if [ -z "$rec" ]; then echo "agent-ask batch: $id has no recommendation; left for its card" >&2; continue; fi
        cmd_answer_cli "$id" "$rec" </dev/null
      done < <(cut -f2 "$AGENT_ASK_BATCH" 2>/dev/null)
      echo "agent-ask batch: took the recommendation on each pending pick" >&2
      return 0 ;;
    '') ;;
    *) echo "usage: agent-ask batch [--take]" >&2; return 2 ;;
  esac
  if [ "$(awk -F'\t' 'NR == 1 { print $1 }' "$AGENT_ASK_BATCH" 2>/dev/null)" = "$today" ]; then
    cut -f2- "$AGENT_ASK_BATCH"; return 0
  fi
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    f="$(ask_file "$id")"
    [ -n "$f" ] && [ "$(field "$f" status)" = pending ] || continue
    [[ "$(field "$f" parked_until)" > "$(now_utc)" ]] && continue
    # Once only: back from its batch park, an ask stays in each day's batch until answered.
    # The stamp goes first, so a run cut off between the two writes leaves it listed, never parked twice.
    [ -z "$(field "$f" batch_parked)" ] || continue
    fm_set "$f" batch_parked "$(now_iso)" || continue
    # cmd_park can exit 0 without its write landing, so the park is read back, not taken on its word.
    cmd_park "$id" </dev/null 2>/dev/null && [[ "$(field "$f" parked_until)" > "$(now_utc)" ]] ||
      { drop_field "$f" batch_parked; echo "agent-ask batch: could not park $id; it stays in the batch" >&2; }
  done < <(cut -f2 "$AGENT_ASK_BATCH" 2>/dev/null)
  mkdir -p "$(dirname "$AGENT_ASK_BATCH")" || return 1
  tmp="$(mktemp "$AGENT_ASK_BATCH.XXXXXX")" || return 1
  "$ASK_BIN/agent-ask" list --all --pending | awk -F'\t' -v day="$today" '
    $33 == "" && ($34 == "self" || $34 == "repo" || $34 == "fleet") {
      q = $6; gsub(/[\t\n]/, " ", q); print day "\t" $1 "\t" $2 "\t" $11 "\t" substr(q, 1, 300) }' > "$tmp" || { rm -f "$tmp"; return 1; }
  mv "$tmp" "$AGENT_ASK_BATCH"
  echo "agent-ask batch: cut today's batch, parked what the last one left open that the batch had not parked before" >&2
  cut -f2- "$AGENT_ASK_BATCH"
}

# older_asks <file>: the pending asks posted before this one that another can join (settle_by_verdict),
# `- <id> (<project>): <question>`, newest first, at most 30.
older_asks() {
  local f="$1" me created g
  me="$(field "$f" id)"; created="$(field "$f" created)"
  while IFS= read -r g; do
    load_ask "$g"
    [ "${ASK[id]:-}" != "$me" ] && [[ "${ASK[created]:-}" < "$created" ]] && joinable || continue
    printf '%s\t- %s (%s): %s\n' "${ASK[created]}" "${ASK[id]}" "${ASK[project]:-}" "${ASK[question]:-}"
  done < <(ask_files --all | ask_open_files) |
    sort -r | awk 'NR<=30' | cut -f2-
}

# joinable: the ask in ASK (load_ask) is pending, not parked, and can take another session's
# question: a question or gate (an approval and an audit are the human's own review), with no
# resume command of its own. Read from ASK, since older_asks runs it on every pending ask per judge call.
joinable() {
  local r="${ASK[resume]:-}" p="${ASK[parked_until]:-}"
  [ "${ASK[status]:-}" = pending ] && [ "${ASK[kind]:-}" != approval ] && [ -z "${ASK[audit_of]:-}" ] &&
    { [ -z "$r" ] || [ "$r" = "$REOPEN_RESUME" ]; } && { [ -z "$p" ] || ! [[ "$p" > "$(now_utc)" ]]; }
}

# settle_by_verdict <file>: close the ask on what the judge said already settles it
# (policy, Settled already), each premise checked again here, since the model only reads text.
# `ask:<id>`: an older joinable ask asks the same, so this ask's sessions wait on that one and this
# one is cancelled. Prints `joined <id>`. Fails, changing nothing, on any other verdict or a premise gone. Never an
# approval, an audit, an ask a queue item waits on (a join cancels it, which leaves the item held),
# or one with a resume command of its own.
settle_by_verdict() {
  local f="$1" by id
  by="$(field "$f" judge_settled_by)"; id="$(field "$f" id)"
  [ -n "$by" ] || return 1
  load_ask "$f"; joinable && ! queue_waits "$id" && [ -n "${QUEUE_READ:-}" ] || return 1
  case "$by" in
    ask:?*)
      # Only an ask with sessions to move and no blocker key of its own (a later post on that key
      # looks for this file) joins another.
      [ -n "$(ask_sessions "$f")" ] && [ -z "${ASK[blocker]:-}" ] || return 1
      local to; to="$(ask_file "${by#ask:}")"
      [ -n "$to" ] && [[ "$(field "$to" created)" < "${ASK[created]:-}" ]] && { load_ask "$to"; joinable; } || return 1
      join_ask "$f" "$to" || return 1
      close_ask cancelled "$id" "joined $(field "$to" id): the same question" 2>/dev/null
      printf 'joined %s\n' "$(field "$to" id)" ;;
    *) return 1 ;;
  esac
}

# join_ask <from file> <to file>: every session waiting on <from> waits on <to> as well, with the
# reopen-on-answer of each that had one, in one locked write. Fails, writing nothing, when <to> was
# answered or cancelled meanwhile.
join_ask() {
  local from="$1" to="$2" sid add=() reopen=()
  while IFS= read -r sid; do add+=("$sid"); done < <(ask_sessions "$from")
  [ "$(field "$from" resume)" != "$REOPEN_RESUME" ] ||
    while IFS= read -r sid; do reopen+=("$sid"); done < <(reopen_sessions "$from")
  (
    command -v flock >/dev/null 2>&1 && flock 9
    [ "$(field "$to" status)" = pending ] || exit 1
    for sid in "${add[@]}"; do grep -qxF "claude_session: $sid" "$to" || printf 'claude_session: %s\n' "$sid" >> "$to"; done
    [ "${#reopen[@]}" -eq 0 ] || add_reopen "$to" "${reopen[@]}"
  ) 9>"$(dirname "$to")/.lock" || return 1
  queue_changed
}

# add_reopen <file> <sid>...: the answer reopens each session too. The caller holds the ask dir's
# lock. An ask set to reopen before `reopen:` lines existed reopened its asker; that one is kept.
add_reopen() {
  local f="$1" sid; shift
  [ "$(field "$f" resume)" != "$REOPEN_RESUME" ] || grep -q '^reopen: ' "$f" ||
    printf 'reopen: %s\n' "$(field "$f" claude_session)" >> "$f"
  for sid; do grep -qxF "reopen: $sid" "$f" || printf 'reopen: %s\n' "$sid" >> "$f"; done
  [ "$(field "$f" resume)" = "$REOPEN_RESUME" ] || FM_LOCKED=1 fm_set "$f" resume "$REOPEN_RESUME"
}

# ask_text <file>: the ask's words the judge reads, on one line, for the policy's floors.
ask_text() {
  local k; for k in task question context options option_notes recommend_why; do printf '%s ' "$(field "$1" "$k")"; done
}

# judge_record <file> <judge> <rule> <reason> <call id> [<key> <value>...]: the verdict's fields
# on the ask, with any more of the verdict's pairs ahead of them, in one write. A judge the guard
# (judge_guarded) ends between writes left `judge` set with no `judge_rule`, which the guard reads
# as a verdict and nothing answers (agent_ask_judge.bats, run 45675382228).
judge_record() {
  local f="$1" kv=("${@:6}" judge "$2")
  [ -n "$3" ] && kv+=(judge_rule "$3")
  kv+=(judge_reason "$(oneline "$4")")
  [ -n "$5" ] && kv+=(judge_call "$5")
  fm_set "$f" "${kv[@]}" judged_at "$(now_iso)"
  queue_changed
}
