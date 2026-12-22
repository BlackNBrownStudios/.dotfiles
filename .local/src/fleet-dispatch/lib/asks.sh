# shellcheck shell=bash
# fleet-dispatch lib/asks.sh: The asks dispatch posts headless, and the one ask that parks an item reap cannot settle on its own (ask_post, ask_stuck, merge_ask, park_on_ask, ask_answered_requeue, queue_on_ask).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_read <agent-ask args>... -- the one site dispatch reads agent-ask from (shape-grow's coupling ratchet counts sites).
ask_read() { agent-ask "$@" </dev/null 2>/dev/null; }
# ask_post <agent-ask post args>... -> the id of the ask one headless `agent-ask post` took: no session owns a
# dispatch ask, so it runs with no session's identity. A fresh id must read back (ask_show). An action is no
# decision: post routes it to a human-sheet row (route_physical), or joins one already routed (joined_reply), exit 2
# with no id on stdout; both name the ask standing for the act as "ask <id> stands for it" (pinned in
# agent_ask_post.bats), and that ask is the id. Why: read as a failed post, a cancelled ask was posed again every
# pass, 28 holds and sheet rows for 13uTud (ar-5747). Fails, printing "exit <rc>: <why>", when no ask took it.
ask_post() {
  local out err id rc=0
  err=$(scratch_mktemp) || { echo "no temp file"; return 1; }
  out=$(env -u CLAUDE_CODE_SESSION_ID -u TMUX -u TMUX_PANE -u AGENTCTL_NAME -u AGENT_QUEUE_ITEM agent-ask post "$@" </dev/null 2>"$err") || rc=$?
  id=$(tail -n 1 <<<"$out")
  if [ "$rc" = 2 ] && [[ $(<"$err") =~ [Aa]sk\ ([A-Za-z0-9_-]+)\ stands\ for\ it ]]; then id=${BASH_REMATCH[1]}
  elif [ "$rc" != 0 ] || ! [[ $id =~ ^[A-Za-z0-9_-]+$ ]] || ! ask_show "$id" >/dev/null; then
    echo "exit $rc: $(tr -cd ' -~' <"$err" | cut -c1-200)"; rm -f "$err"; return 1
  fi
  rm -f "$err"; echo "$id"
}

# The one choice every ask_stuck ask offers: a join must post the shared ask's own options (agent-ask post).
STUCK_OPTS='retry=a fresh session takes the item, your answer its direction|close=close the item (and its PR) as not worth more work'

# ask_stuck <slug> <item json> <cause> <question> <context> [kind] -> "ask <id>" once the human is asked: one ask_post, in the project project_board names (dotfiles-private -> agent-runtime),
# with blocker fleet-dispatch/<project>:<cause>, so a second item on that cause joins the open ask and adds its
# context, and `--task <slug>`; the item records `ask: <id>` (a joining item too, which the ask's task: does not
# name), where item_ask finds it and park_on_ask holds the item on it, and the answer releases it (one the judge gave
# inside the post, ask_answered_requeue). Replaces the agent row dispatch filed about its own items (file_row, ar-9811): such a row was a
# second record of the item, worked by a session that was not its own. [kind] (default gate) is approval for an ask the
# judge must not answer: an approval goes to the human (judge.rs first_call). Fails, saying why on stderr, when no ask took it or the item did not record it.
ask_stuck() {
  local prof p b id
  IFS=$'\x1f' read -r prof p < <(jq -r '[.profile // "", .project // ""] | join("\u001f")' <<<"$2")
  b=$(project_board "$p"); p=${b:-$p}
  if ! id=$(ask_post --kind "${6:-gate}" --project "${p:-agent-runtime}" ${prof:+--profile "$prof"} --task "$1" \
      --blocker "fleet-dispatch/${p:-agent-runtime}:$3" --options "$STUCK_OPTS" --recommend retry \
      --why "the item's note says what was tried; your answer goes into its next brief" --context "queue item $1: $5" -- "$4"); then
    say "ask_stuck: agent-ask post took no ask about queue item $1 ($id)"
    echo "not asked: agent-ask post ${id%%:*}"; return 1
  fi
  # Unrecorded, it fails: reap_stuck counts an ask only by the item's ask:, and the next pass's post joins this one by its blocker (ar-10202).
  agent-queue set "$1" "ask=$id" >/dev/null 2>&1 || { say "ask_stuck: queue item $1 did not record ask $id; the next pass joins it"; echo "not recorded: ask $id"; return 1; }
  echo "ask $id"
}

# oom_ask <item json> -- pick_item holds the item on gate oom (oom_here). Once no other worker may ever take it
# (host_takers may names none outside its oom:; one full or unreachable takes it later), one ask of its own, and the item
# waits queued on it. An approval, as the judge answers a gate ask itself and nobody would see the wait; oom_answered acts
# on the answer. Nothing on a dry or trainee pass, or when the item or the asks cannot be read (ar-11286).
oom_ask() {
  local slug name a it oom
  [ "$DRY" = 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ] || return 0   # mechanism: a dry run's and the trainee floor's own marks
  IFS=$'\x1f' read -r slug oom < <(jq -r '[.slug, .oom // ""] | join("\u001f")' <<<"$1")
  while read -r name; do [[ -z "$name" || " $oom " == *" $name "* ]] || return 0; done < <(host_takers "$1" may)
  # Read again: a later round of this pass still holds the item as it was before an earlier one asked.
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || return 0
  ! oom_answered "$it" >/dev/null || return 0
  a=$(item_ask "$slug" "$it") || return 0
  if [ -z "$a" ]; then
    # The cause names the item: a shared one would join a second item's ask to the first's question and answer.
    ask_stuck "$slug" "$it" "oom-killed here $slug" "Queue item $slug was OOM-killed on $FLEET_HOST and no other worker takes it: run it there again?" \
      "its run was OOM-killed on $FLEET_HOST, and no other fleet worker takes it. Either answer takes that machine out of its oom: mark and starts a session on it there: retry works it again, so it can be OOM-killed again; close has that session close it." approval >/dev/null || return 0
    it=$(agent-queue show "$slug" --json 2>/dev/null) && a=$(item_ask "$slug" "$it") && [ -n "$a" ] || return 0
    logline "queue item $slug: OOM-killed on $FLEET_HOST and no other worker takes it, ask ${a%%=*}"
  fi
  [[ " $(jq -r '.tags // ""' <<<"$it") " != *" ask:$a "* ]] || return 0   # an earlier round queued it
  queue_on_ask "$slug" "$(jq -r '.tags // ""' <<<"$it")" "$a" queued || say "queue item $slug: ask ${a%%=*} is filed, but the item was not queued on it"
}

# oom_answered <item json> -> the item without this machine in oom: and without ask:, once its oom_ask is answered and the
# item has not gone back to the queue since (a later OOM kill asks anew): the answer is what clears the mark, else the
# retried item waits on gate oom again. Another machine's mark stays. Its `ask:<id>` tag stays, so the next brief carries
# the decision (ask_decisions). A dry pass reads it so and writes nothing. Fails, changing nothing, for any other ask or
# one unanswered or unread.
oom_answered() {
  local slug id rq ask at out
  IFS=$'\x1f' read -r slug id rq < <(jq -r '[.slug, .ask // "", .requeued // ""] | join("\u001f")' <<<"$1")
  [ -n "$id" ] && ask=$(ask_show "$id") && grep -qx 'status: answered' <<<"$ask" &&
    grep -q '^blocker: fleet-dispatch/.*:oom-killed-here-' <<<"$ask" &&
    at=$(date -d "$(sed -n '/^answered_at: /{s///p;q;}' <<<"$ask")" +%s 2>/dev/null) &&
    { [ -z "$rq" ] || [ "$(date -d "$rq" +%s 2>/dev/null || echo 0)" -le "$at" ]; } || return 1
  out=$(jq -c --arg h "$FLEET_HOST" '((.oom // "") | split(" ") - [$h, ""] | join(" ")) as $o
    | del(.oom, .ask) + (if $o == "" then {} else {oom: $o} end)' <<<"$1") || return 1
  [ "$DRY" != 0 ] || agent-queue set "$slug" "oom=$(jq -r '.oom // ""' <<<"$out")" ask= >/dev/null 2>&1 || return 1
  printf '%s\n' "$out"
}

# The choice a merge ask offers; merge_approved reads approve alone as the go.
MERGE_OPTS='approve=a lander merges the PR as it stands at this head|hold=it stays parked: merge it yourself, or say what to change'

# merge_ask <slug> <item json> <head> <color> <session> -> "merge ask <id>" once the human is asked to approve a green
# PR of a human_approves_pr item (legal-pr, auth-pr) at <head>: one approval ask per head (the judge answers no
# approval, judge.rs first_call), recorded as `merge_ask: <id> <head>`, where merge_approved reads it and the answer
# approve gives the PR its lander (own_parked_pr). A push needs a new approval, so a new head asks again and cancels the
# old head's ask while it is pending. Filed with no --task: item_ask would park the review item on it (settle_item),
# off its PR, and an answer would restart it as a PR-only draft. No --check either: agent-ask refuses one on an
# approval, so reap cancels it when the PR merges or closes without it (merge_ask_drop). Nothing for another color, an
# unrecorded session, a head whose ask is not cancelled, or a PR pr_open_at_filing's live read no longer finds open at
# <head>; a post no ask took is logged and asked again next pass.
merge_ask() {
  local pr project prof title old at b p id
  [ "$4" = green ] && [ -n "$3" ] && [ "$5" != unrecorded ] && human_approves_pr "$2" || return 0
  IFS=$'\x1f' read -r pr project prof title old < <(jq -r '[.pr // "", .project // "", .profile // "", .title // "", .merge_ask // ""] | join("\u001f")' <<<"$2")
  read -r old at <<<"$old"
  # an ask cancelled at this head (expire, or by hand) asked nobody, so it asks again
  [ "$at" = "$3" ] && [ "$(sed -n 's/^status: //p' <<<"$(ask_show "$old")")" != cancelled ] && return 0
  pr_open_at_filing "$1" "$2" "$3" || return 0
  b=$(project_board "$project"); p=${b:-$project}
  if ! id=$(ask_post --kind approval --project "${p:-agent-runtime}" ${prof:+--profile "$prof"} --options "$MERGE_OPTS" \
      --recommend approve --why "its checks are green at this head; approve once its text reads right to you" \
      --context "PR $pr = the pull request of queue item $1 ($title), green at head ${3:0:12}. It is a privacy or terms draft (legal-pr) or login or access-control code (auth-pr), so no agent merges it until you approve it. Approve lets dispatch's lander merge it as it stands; a push after this asks again." \
      -- "Merge PR $pr at ${3:0:12}?"); then
    logline "queue item $1: PR $pr green at ${3:0:12} waits on the human, and no merge ask took it ($id); the next pass asks again"; return 0
  fi
  agent-queue set "$1" "merge_ask=$id $3" "note=PR $pr green at ${3:0:12}; it merges once you approve ask $id" >/dev/null ||
    { ask_read drop "$id" "not recorded on queue item $1; the next pass asks again" >/dev/null
      logline "queue item $1: merge ask $id did not record, so it is cancelled; the next pass asks again"; return 0; }
  # the old head's ask asks about a head no lander can merge any more
  merge_ask_drop "$2" "PR $pr moved to ${3:0:12}: ask $id asks about that head"
  logline "queue item $1: PR $pr green at ${3:0:12}, merge ask $id"
  echo "merge ask $id (queue item $1, PR $pr green at ${3:0:12})"
}

# merge_ask_drop <item json> <why> -- cancels the item's merge ask (`merge_ask: <id> <head>`) while it is still pending:
# its PR moved on to another head (merge_ask), or merged or closed without it (reap_close_ok, settle_closed). Nothing
# for an item with none or an ask already settled.
merge_ask_drop() {
  local id
  read -r id _ <<<"$(jq -r '.merge_ask // ""' <<<"$1")"
  [ -n "$id" ] && [ "$(sed -n 's/^status: //p' <<<"$(ask_show "$id")")" = pending ] || return 0
  ask_read drop "$id" "$2" >/dev/null || logline "merge ask $id: not cancelled ($2)"
}

# park_on_ask <slug> <why> [states] -> what ask_home did, once the item, read live and in one of <states> (default:
# running, review, queued), is parked on its ask (item_ask): its board row, else queued/ held on the ask (ask_home). An
# item left running or in review would never hear the answer, since only a hold releases on it. Fails when the item is in
# no such state, has no ask, or the move was refused; settle_item parks it on a later pass. An ask already answered
# when it parks goes to ask_answered_requeue instead.
park_on_ask() {
  local it st tag
  it=$(agent-queue show "$1" --json 2>/dev/null) && st=$(item_state "$1" "$it") &&
    case " ${3:-running review queued} " in *" $st "*) ;; *) false ;; esac &&
    tag=$(item_ask "$1" "$it") || return 1
  if [ -n "$tag" ]; then ask_home "$1" "$it" "$tag" "$st" "$2"; else ask_answered_requeue "$1" "$it" "$st"; fi
}

# ask_answered_requeue <slug> <item json> <state> -> what it did, once the item's recorded ask (`ask:`), answered
# and not yet delivered to it (no requeue since the answer: agent-queue stamps `requeued:` on every move back to
# queued, a delivery included, and a session may rewrite its tags), sends it back to the queue as agent-ask requeue_one does: tagged
# `ask:<id>=<every option>`, which its next brief reads the decision from, and moved to queued --if <state>. The
# judge answers inside `agent-ask post` (answer_live), where the answer goes to the asker on stderr and no delivery
# runs, so the item was never held on it for the answer to release: ar-8863 sat in review and was asked "retry or close?"
# every pass, each answered retry within seconds and none delivered (ar-9893). Fails, moving nothing, on an ask
# still pending, unread, or already delivered, or when the move was refused (its tag then comes off again).
ask_answered_requeue() {
  local id tags rq ask at opts ans
  IFS=$'\x1f' read -r id tags rq < <(jq -r '[.ask // "", .tags // "", .requeued // ""] | join("\u001f")' <<<"$2")
  [ -n "$id" ] && ask=$(ask_show "$id") && grep -qx 'status: answered' <<<"$ask" &&
    at=$(date -d "$(sed -n '/^answered_at: /{s///p;q;}' <<<"$ask")" +%s 2>/dev/null) &&
    { [ -z "$rq" ] || [ "$(date -d "$rq" +%s 2>/dev/null || echo 0)" -le "$at" ]; } || return 1
  # the options as item_ask tag()s them: each one's first word, joined by +
  opts=$(awk '/^options: /{sub(/^options: /, ""); n = split($0, o, "|"); t = ""
    for (i = 1; i <= n; i++) { sub(/ .*/, "", o[i]); if (o[i] != "") t = t (t == "" ? "" : "+") o[i] }; print t; exit}' <<<"$ask")
  ans=$(sed -n '/^answer: /{s///p;q;}' <<<"$ask" | cut -c1-80)
  queue_on_ask "$1" "$tags" "$id${opts:+=$opts}" "$3" || return 1
  echo "requeued with ask $id's answer ($ans)"
}

# queue_on_ask <slug> <tags> <ask tag> <state> -- the one writer of a wait on an ask in the queue: the item takes
# `ask:<id>[=<option>[+<option>]]` (item_ask's tag, unless <tags>, its tags as read, already hold that ask) and moves
# to queued/ --if <state> (a queued one stays), keeping pr:, open_pr:, branch: and salvage:. The tag is the hold (agent-queue hold_for): dispatch starts
# nothing held on a pending ask, and the answer releases it, its decision in the next brief (ask_decisions). Fails, the tag
# taken off again, when the move was refused (the item left <state> meanwhile). Its cause is blocked, so the run
# files unrated: a wait on the human is no model's redo (lib/end-reasons.sh). Its ledger line reads `<state> -> queued: on ask
# <id>`, the why flow.json's ask loop matches.
queue_on_ask() {
  local tag="ask:$3" had=''
  case " $2 " in *" ask:${3%%=*} "* | *" ask:${3%%=*}="*) had=1 ;; esac
  [ -n "$had" ] || agent-queue set "$1" "tags=${2:+$2 }$tag" >/dev/null 2>&1 || return 1
  agent-queue move "$1" queued --cause blocked --if "$4" --why "on ask ${3%%=*}" >/dev/null 2>&1 && return 0
  [ -n "$had" ] || agent-queue set "$1" "tags=$2" >/dev/null 2>&1 || say "queue_on_ask: queue item $1 keeps a stray $tag tag"
  return 1
}
