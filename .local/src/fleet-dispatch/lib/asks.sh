# shellcheck shell=bash
# fleet-dispatch lib/asks.sh: The asks dispatch posts headless, and the one ask that parks an item reap cannot settle on its own (ask_post, ask_stuck, merge_ask, park_on_ask, queue_on_ask; the first, second and fourth are fleet src/dispatch/stuck.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_read <agent-ask args>... -- the one site dispatch reads agent-ask from (shape-grow's coupling ratchet counts sites).
ask_read() { agent-ask "$@" </dev/null 2>/dev/null; }
# ask_post <agent-ask post args>... -> the id of the ask one headless post took (fleet src/dispatch/stuck.rs);
# fails, printing "exit <rc>: <why>", when no ask took it.
ask_post() { dispatch_store ask-post "$@" </dev/null; }

# ask_stuck <slug> <item json> <cause> <question> <context> [kind] -> "ask <id>" once the human is asked about the
# item, keyed by its cause, and the item records it (stuck.rs); fails, printing why not.
ask_stuck() { dispatch_store ask-stuck --cause "$3" --question "$4" --context "$5" --kind "${6:-gate}" -- "$1" <<<"$2"; }

# oom_ask <item json> -- an item held on gate oom (oom_here) that no worker outside its oom: may ever take (host_takers may)
# gets one approval ask, as the judge answers a gate ask unseen, and waits on it (park_on_ask). Either answer starts it
# again, so a queued item's oom: loses this machine at once and the ask's hold keeps it off until then (ar-11286).
oom_ask() {
  local name it a slug; slug=$(jq -r .slug <<<"$1")
  [ "$DRY" = 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ] || return 0   # mechanism: a dry run's and the trainee floor's own marks
  # Read again: a later round of this pass still holds the item as it was before an earlier one parked it.
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ "$(item_state "$slug" "$it")" = queued ] && oom_here "$it" || return 0
  while read -r name; do [[ " $(jq -r .oom <<<"$it") " == *" $name "* ]] || return 0; done < <(host_takers "$it" may)
  a=$(item_ask "$slug" "$it") || return 0
  # The cause names the item: a shared one would join a second item's ask to the first's question and answer.
  [ -n "$a" ] || ask_stuck "$slug" "$it" "oom-killed here $slug" "Queue item $slug was OOM-killed on $FLEET_HOST and no other worker takes it: run it again?" \
    "its run was OOM-killed on $FLEET_HOST, and no other fleet worker takes it. Either answer starts a session on it again, there too: retry works it again, so it can be OOM-killed again; close has that session close it." approval >/dev/null || return 0
  a=$(park_on_ask "$slug" "OOM-killed on $FLEET_HOST and no other worker takes it" queued) || return 0
  logline "queue item $slug: $a"
  [ "$(item_state "$slug")" != queued ] || agent-queue set "$slug" "oom=$(jq -r --arg h "$FLEET_HOST" '.oom | split(" ") - [$h] | join(" ")' <<<"$it")" >/dev/null 2>&1 ||
    say "queue item $slug: parked on its ask, but its oom: mark was not cleared"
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
merge_ask_drop() { local id; read -r id _ <<<"$(jq -r '.merge_ask // ""' <<<"$1")"; ask_drop "$id" "$2"; }
# ask_drop <id> <why> -- cancels that ask while it is still pending.
ask_drop() {
  [ -n "$1" ] && [ "$(sed -n 's/^status: //p' <<<"$(ask_show "$1")")" = pending ] || return 0
  ask_read drop "$1" "$2" >/dev/null || logline "ask $1: not cancelled ($2)"
}

# park_on_ask <slug> <why> [states] -> what it did once the item, read live and in one of <states> (default: running,
# review, queued), is held on its ask, or requeued with an answer it never heard (stuck.rs); fails when it was not.
park_on_ask() { dispatch_store park-on-ask --why "$2" --states "${3:-running review queued}" -- "$1" </dev/null; }

# queue_on_ask <slug> <tags> <ask tag> <state> -- the item waits in queued/ on the ask, moved --if <state> (fleet
# src/dispatch/askhome.rs). Fails when the move was refused.
queue_on_ask() { dispatch_store queue-on-ask --tags "$2" --tag "$3" --state "$4" -- "$1" </dev/null; }
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8103 (P29) | system: dispatch
