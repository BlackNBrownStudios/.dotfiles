# shellcheck shell=bash
# fleet-dispatch lib/asks.sh: The asks dispatch posts headless, and the one ask that parks an item reap cannot settle on its own (ask_post, ask_stuck, park_on_ask, queue_on_ask; the first three are fleet src/dispatch/stuck.rs, the merge asks mergeask.rs).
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

# refused_ask <item json> <why> -- an item whose own harness refuses it for what the item is (route_place's ROUTE_LASTING) can
# never start, so it goes back to its board row behind one approval ask that names the refusal, and the answer starts it
# again (ar-12201: agy-dispatch-live-check was skipped no-route on every pass for three hours). Not on a dry run or the trainee floor.
refused_ask() {
  local it a slug; slug=$(jq -r .slug <<<"$1")
  [ "$DRY" = 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ] || return 0   # mechanism: a dry run's and the trainee floor's own marks
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ "$(item_state "$slug" "$it")" = queued ] || return 0
  a=$(item_ask "$slug" "$it") || return 0
  [ -n "$a" ] || ask_stuck "$slug" "$it" "no agent takes $slug" "No agent may take queue item $slug: $2. Retry it once its agent or brief is fixed, or close it?" \
    "every agent it may run on refuses it for what it is: $2. Fixing its agent: pin or brief and retry starts it; close drops it." approval >/dev/null || return 0
  a=$(park_on_ask "$slug" "no agent may take it: $2" queued) || return 0
  logline "queue item $slug: $a"
}

# merge_ask_drop <item json> <why> -- cancels the item's merge ask while it is still pending (fleet src/dispatch/mergeask.rs).
merge_ask_drop() { dispatch_store merge-ask-drop --why "$2" <<<"$1"; }
# ask_drop <id> <why> -- cancels that ask while it is still pending.
ask_drop() { dispatch_store ask-drop --why "$2" -- "$1" </dev/null; }

# park_on_ask <slug> <why> [states] -> what it did once the item, read live and in one of <states> (default: running,
# review, queued), is held on its ask, or requeued with an answer it never heard (stuck.rs); fails when it was not.
park_on_ask() { dispatch_store park-on-ask --why "$2" --states "${3:-running review queued}" -- "$1" </dev/null; }

# queue_on_ask <slug> <tags> <ask tag> <state> -- the item waits in queued/ on the ask, moved --if <state> (fleet
# src/dispatch/askhome.rs). Fails when the move was refused.
queue_on_ask() { dispatch_store queue-on-ask --tags "$2" --tag "$3" --state "$4" -- "$1" </dev/null; }
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8103 (P29) | system: dispatch
