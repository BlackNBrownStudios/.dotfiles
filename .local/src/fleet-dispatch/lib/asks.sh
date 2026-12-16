# shellcheck shell=bash
# fleet-dispatch lib/asks.sh: The asks dispatch posts headless, and the one ask that parks an item reap cannot settle on its own (ask_post, item_cause, ask_stuck, park_on_ask).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_post <agent-ask post args>... -> the id of the ask one headless `agent-ask post` took: no session owns a
# dispatch ask, so it runs with no session's identity. A fresh id must read back (ask_show). An action is no
# decision: post routes it to a human-sheet row (route_physical), or joins one already routed (joined_reply), exit 2
# with no id on stdout; both name the ask standing for the act as "ask <id> stands for it" (pinned in
# agent_ask_post.bats), and that ask is the id. Why: read as a failed post, a cancelled ask was posed again every
# pass, 28 holds and sheet rows for 13uTud (ar-5747). Fails, printing "exit <rc>: <why>", when no ask took it.
ask_post() {
  local out err id rc=0
  err=$(mktemp) || { echo "no temp file"; return 1; }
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

# item_cause <item json> <fallback> -> the cause an ask about the item is keyed by: its `cause:` tag (the
# red items one fault raised share it), else <fallback>.
item_cause() {
  local c; c=$(jq -r '.tags // "" | [scan("(?:^| )cause:([^ ]+)")[0]] | first // empty' <<<"$1")
  if [ -n "$c" ]; then echo "cause-$c"; else echo "$2"; fi
}

# ask_stuck <slug> <item json> <cause> <question> <context> -> "ask <id>" once the human is asked: one ask_post, in the project project_board names (dotfiles-private -> agent-runtime),
# with blocker fleet-dispatch/<project>:<cause>, so a second item on that cause joins the open ask and adds its
# context, and `--task <slug>`; the item records `ask: <id>` (a joining item too, which the ask's task: does not
# name), where item_ask finds it and park_on_ask parks the item on it, and agent-ask requeue_waiting sends it back
# with the answer. Replaces the agent row dispatch filed about its own items (file_row, ar-9811): such a row was a
# second record of the item, worked by a session that was not its own. Fails, saying why on stderr, when no ask took it.
ask_stuck() {
  local prof p b id
  IFS=$'\x1f' read -r prof p < <(jq -r '[.profile // "", .project // ""] | join("\u001f")' <<<"$2")
  b=$(project_board "$p"); p=${b:-$p}
  if ! id=$(ask_post --kind gate --project "${p:-agent-runtime}" ${prof:+--profile "$prof"} --task "$1" \
      --blocker "fleet-dispatch/${p:-agent-runtime}:$3" --options "$STUCK_OPTS" --recommend retry \
      --why "the item's note says what was tried; your answer goes into its next brief" --context "queue item $1: $5" -- "$4"); then
    say "ask_stuck: agent-ask post took no ask about queue item $1 ($id)"
    echo "not asked: agent-ask post ${id%%:*}"; return 1
  fi
  agent-queue set "$1" "ask=$id" >/dev/null 2>&1 || say "ask_stuck: queue item $1 did not record ask $id; its task: line still names it"
  echo "ask $id"
}

# park_on_ask <slug> <why> [states] -> what ask_home did, once the item, read live and in one of <states> (default:
# running, review, queued), is parked on its ask (item_ask): its board row, else waiting/. agent-ask requeues only a
# waiting item the ask names, so an item left where it was would never hear the answer. Fails when the item is in
# no such state, has no ask, or the move was refused; settle_item parks it on a later pass.
park_on_ask() {
  local it st tag
  it=$(agent-queue show "$1" --json 2>/dev/null) && st=$(item_state "$1" "$it") &&
    case " ${3:-running review queued} " in *" $st "*) ;; *) false ;; esac &&
    tag=$(item_ask "$1" "$it") && [ -n "$tag" ] && ask_home "$1" "$it" "$tag" "$st" "$2"
}
