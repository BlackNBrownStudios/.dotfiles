#!/usr/bin/env bats
# fleet-sessions queue items (src/sessions/items.rs, facts.rs): the item a session runs, the asks an item holds and
# the rows an item hands off, joined to a session by id.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.

load 'common'

@test "end to end: a pending ask pages once across a branch switch and a push, and the next ask pages again (ar-233)" {
  landed_fixture
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'ship it?' >/dev/null
  id="$(basename "$(find "${AGENT_ASK_ROOT:-$HOME/.agent/asks}" -name '*.md' | awk 'NR<=1')" .md)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate sid-9 "$(jq -r .fact <<<"$output")"

  # the session carries on onto a new branch with an open PR, then pushes to it
  git -C "$SANDBOX/wt" checkout -q -b feat/y
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m more
  printf 'feat/y\t876\tOPEN\tPENDING\t%s\n' "$(git -C "$SANDBOX/wt" rev-parse HEAD)" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.bucket) \(.branch) \(.pr)"' <<<"$output")" = 'NEEDS feat/y 876' ]
  [ "$(jq -r .escalated <<<"$output")" = true ]
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m push
  printf 'feat/y\t876\tOPEN\tPENDING\t%s\n' "$(git -C "$SANDBOX/wt" rev-parse HEAD)" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .escalated <<<"$output")" = true ]

  # answered, the session leaves NEEDS on the next tick; its next ask is a new page
  "$AGENT_ASK" answer "$id" yes >/dev/null
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(jq -r '.sessions[0].bucket' "$XDG_STATE_HOME/fleet/state.json")" = WORKING ]
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'and the docs?' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .escalated <<<"$output")" = false ]
}

@test "a session working a queue item carries the item as dispatch; others carry null" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]

  queue_item running lab:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = 'apociseum: fix-wave-save' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 1 --partial '[dispatch: apociseum: fix-wave-save]'

  # A value with no server names no session, and the same name on another server is not this one.
  rm -r "$HOME/.agent/queue/running"; queue_item running s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  rm -r "$HOME/.agent/queue/running"; queue_item running default:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]

  # A recycled lane: an item that records sessions: tags only the Claude whose id it holds, not the next Claude on that tmux session.
  rm -r "$HOME/.agent/queue/running"; queue_item running lab:s1
  sed -i '/^---$/i sessions: sid-1' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  refute_output --partial '[dispatch:'

  # When the item's sessions: includes this Claude's id, it carries the dispatch tag again.
  sed -i 's/^sessions: sid-1$/sessions: sid-1 sid-9/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .dispatch <<<"$output")" = 'apociseum: fix-wave-save' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 1 --partial '[dispatch: apociseum: fix-wave-save]'
}

@test "a Codex run's row reads WORKING busy and joins its queue item by thread id" {
  landed_fixture
  local row
  row="{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"busy\",\"plan_mode\":false,\"session_id\":\"th-1\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$(date +%s),\"context_tokens\":0,\"plan_file\":\"\",\"transcript\":\"\",\"edited_files\":[],\"account\":\"codex\",\"harness\":\"codex\"}"
  printf '#!/usr/bin/env bash\necho %q\nexit 0\n' "$row" > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: cx-1\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: board:apociseum:ar-7\norigin: run\nagent: codex\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s1\nsessions: th-0 th-1\n---\nfix it\n' \
    > "$HOME/.agent/queue/running/20261103-100000-cx-1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"cx-1","is":"own","row":"apociseum:ar-7"},"dispatch"]' ]
  # negative control: a panel that lists no Codex run gives no row at all
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_output ''
}

@test "a session's row names its queue item, the board row and who started it (by), by the same join as its bucket" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .item <<<"$output")" = null ]
  # dispatched: its tmux session, a board row
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: ar-9\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: board:apociseum:ar-9\norigin: run\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s1\n---\nfix wave save\n' \
    > "$HOME/.agent/queue/running/20261103-100000-ar-9.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"ar-9","is":"own","row":"apociseum:ar-9"},"dispatch"]' ]
  # added by hand: no session:, only this Claude session among its sessions, its story row in row:
  rm -r "$HOME/.agent/queue/running"; mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: hand-fix\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nrow: agent-runtime:ar-660\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-9\n---\nfix it\n' \
    > "$HOME/.agent/queue/running/20261103-100000-hand-fix.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item, .by]' <<<"$output")" = '[{"slug":"hand-fix","is":"own","row":"agent-runtime:ar-660"},"hand"]' ]
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  # two running here: the row names the first, and `also` the rest, so the Queue finds each one's session
  printf 'slug: side-fix\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:05:00Z\nsessions: sid-9\n---\nfix it too\n' \
    > "$HOME/.agent/queue/running/20261103-100500-side-fix.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item.slug, .item.also]' <<<"$output")" = '["hand-fix",["side-fix"]]' ]
}

@test "end to end: a failed agent-queue read is unreadable and keeps the rows' last cells, never 'no items' (ar-2839)" {
  clean_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  # running here with nothing on the branch: STALLED by its item
  queue_item running lab:s1
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(cut -f10 "$FLEET_SHEPHERD_DIR/watch.state")" = STALLED ]
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/state.ok"
  # the lock busy past LOCK_WAIT: the read is refused. Read as no items, the row would be CHAT.
  export AGENT_QUEUE_LOCK_WAIT=1
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '["agent-queue"]' ]
  cmp "$SANDBOX/state.ok" "$FLEET_SHEPHERD_DIR/watch.state"
  [ -z "$(watch_log)" ]
  # and the session asking to close itself is told to wait, where an item-less CHAT would close now
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_failure 1
  assert_output 'after: this pass could not read agent-queue; ask again once it reads'

  # NEGATIVE CONTROL: a good read that really has no item logs the move, names nothing unreadable,
  # and the same CHAT row closes now
  flock -u 9
  rm -r "$HOME/.agent/queue/running"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '[]' ]
  run watch_log
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  stage STALLED -> CHAT'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_success
  assert_line --index 0 --partial 'now: '
}

@test "end to end: a session whose item handed off its pushed branch (salvage: its HEAD) has nothing to land; another head still does (ar-2777)" {
  clean_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f'
  "${g[@]}" push -q origin feat/x 2>/dev/null
  queue_item queued lab:s1
  local f="$HOME/.agent/queue/queued/20261103-100000-fix-wave-save.md"
  sed -i "s|^session: .*|&\nsalvage: feat/x@$("${g[@]}" rev-parse HEAD)\nhandoff: $HOME/.claude/plans/fix-wave-save.md\nhandoffs: 1|" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item fix-wave-save moved on (queued)' ]
  # negative control: a commit past the salvaged head is this session's own, unlanded
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'add g'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '2 file(s) not on the default branch, no PR' ]
}

@test "end to end: a draft branch of an item another session landed has nothing to land; a file the merge lacks still does (ar-5157)" {
  superseded_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  refute_output --partial 'not on the default branch'
  # negative control: an edit to f made after the merge is this session's own, unlanded
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo later > "$SANDBOX/wt/f"; GIT_COMMITTER_DATE=2026-11-25T09:00:00Z "${g[@]}" commit -q -am 'edit f after the merge'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '1 file(s) not on the default branch, no PR' ]
  # negative control: a file the item's merge never changed, from before the merge, is unlanded too
  "${g[@]}" reset -q --hard HEAD~1
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; GIT_COMMITTER_DATE=2026-11-21T12:00:00Z "${g[@]}" commit -q -m 'add g'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '2 file(s) not on the default branch, no PR' ]
}

@test "end to end: a fleet worker's draft branch of an item another session landed reads DONE, not STALLED (ar-5157)" {
  superseded_fixture
  worker_ssh
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r .bucket <<<"$w")" DONE
  # negative control: a merged commit this machine's clone lacks proves nothing
  sed -i "s|^merged: .*|merged: 4594309f2ba9124d2548aa0dd142217711275404|" "$HOME/.agent/queue/done/$(date +%F)/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r '[.bucket, .reason] | join(" ")' <<<"$w")" 'STALLED 1 file(s) not on the default branch, no PR'
}

@test "end to end: an ask a queued item holds through its ask: tag is handed over, not the posting session's open ask" {
  # 2026-11-06: hub/dotfiles:7 queued its next phase behind its own ask, as the LANDED nudge says,
  # and wind-down auto refused it because that ask still read as the session's (ar-764).
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum" "$HOME/.agent/queue/queued"
  printf 'id: Ob1\nstatus: pending\nsession: s1\nclaude_session: sid-9\n' > "$ASK_ROOT/apociseum/Ob1.md"
  queue_item running lab:s1
  "$SANDBOX/bin/agent-queue" move fix-wave-save done --status ok >/dev/null
  # rollout_item <tags>: phase 2 queued with these tags
  rollout_item() {
    printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\ntags: %s\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n---\nPhase 2 of %s: rollout\n' \
      "$1" "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  }
  # negative control: queued with no ask tag, the ask is still the session's open question
  rollout_item night
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  # an item held on another ask does not hand this one over
  rollout_item 'night ask:Zz9=b'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  # held on this ask, with an option or without: DONE, finished, nothing blocks
  for tag in 'ask:Ob1=a' 'ask:Ob1'; do
    rollout_item "night $tag"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = DONE ]
    [ "$(jq -r .finished <<<"$output")" = true ]
    [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
    [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
  done
  # started before the answer, the item still holds the ask: the row does not flip back to NEEDS
  mkdir -p "$HOME/.agent/queue/running"
  mv "$HOME/.agent/queue/queued/20261103-100000-rollout.md" "$HOME/.agent/queue/running/"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .finished <<<"$output")" = true ]
  # the ask still counts in own_asks (2026-11-07)
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # but not one it holds itself: the shepherd's window close sets no reopen for it (ar-4271)
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
}

@test "end to end: an earlier session of the live item filed a pending ask, it is this session's own ask too (ar-4650)" {
  # ar-4640: agent-1 carried on an item whose first session asked onC7wY, and read STALLED with the answer outstanding.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  printf 'id: Old1\nstatus: pending\nsession: s0\nclaude_session: sid-old\n' > "$ASK_ROOT/apociseum/Old1.md"
  queue_item running lab:s1
  # negative control: the item records no earlier session, the ask is nobody's here
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  # the item records both sessions: the earlier one's pending ask is this session's own
  sed -i '/^---$/i sessions: sid-old sid-9' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Old1' ]
  # a later session of the item does not lend its ask to an earlier one
  printf 'id: Late\nstatus: pending\nsession: s3\nclaude_session: sid-late\n' > "$ASK_ROOT/apociseum/Late.md"
  sed -i 's/^sessions: .*/sessions: sid-old sid-9 sid-late/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Old1' ]
  # a session of another item does not lend its ask
  printf 'id: Other\nstatus: pending\nsession: s2\nclaude_session: sid-else\n' > "$ASK_ROOT/apociseum/Other.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # answered: nothing left to wait on
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/apociseum/Old1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
}

@test "end to end: the item running here holds another session's pending ask through its ask: tag, so the session is NEEDS, not STALLED (ar-5878)" {
  # 2026-11-28: dotfiles-agent-39 tagged its adopted item ask:OtPvmy=merge (an approval agent-16 posted) and
  # waited 9h on a green PR; the ar-764 hand-over took the ask from its poster and gave it to nobody.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  printf 'id: Ap1\nstatus: pending\nsession: s0\nclaude_session: sid-gone\n' > "$ASK_ROOT/apociseum/Ap1.md"
  queue_item running lab:s1
  local f="$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  # negative control: no ask: tag, the poster's ask is nobody's here
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
  # tagged, with an option or without: this session waits on it
  for tag in 'ask:Ap1=merge' 'ask:Ap1'; do
    sed -i '/^tags: /d' "$f"; sed -i "/^---\$/i tags: adopt $tag" "$f"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
    [ "$(jq -r .asks <<<"$output")" = 1 ]
    [ "$(jq -r .own_asks <<<"$output")" = 1 ]
    [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Ap1' ]
  done
  # an answered ask holds nothing
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/apociseum/Ap1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .own_asks <<<"$output")" = 0 ]
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
  # ar-13235: filed for this item by a session that never ran it, it holds it with no tag. #8053 sat green on
  # such an ask (XQIhlH), and its session read STALLED and was nudged to land it.
  sed -i '/^tags: /d' "$f"
  printf 'id: For1\nstatus: pending\nsession: s0\nclaude_session: sid-out\ntask: other-item\n' > "$ASK_ROOT/apociseum/For1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
  sed -i 's/^task: .*/task: fix-wave-save/' "$ASK_ROOT/apociseum/For1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask For1' ]
  # about its PR, with no task: as #8053's was; about another PR, it holds nothing
  sed -i "/^---\$/i open_pr: o/r#8053" "$f"
  sed -i 's/^task: .*/task: \nabout_pr: o\/r#7/' "$ASK_ROOT/apociseum/For1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" != NEEDS ]
  sed -i 's/^about_pr: .*/about_pr: o\/r#8053/' "$ASK_ROOT/apociseum/For1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask For1' ]
  # another session's ask, so the shepherd sends no nudge about it; the session's own beside it still counts
  [ "$(jq -c '[.asks, .outside_asks]' <<<"$output")" = '[1,1]' ]
  sed -i "s/^claude_session: .*/claude_session: $(jq -r .session_id <<<"$output")/" "$ASK_ROOT/apociseum/For1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.asks, .outside_asks]' <<<"$output")" = '[1,0]' ]
}

@test "end to end: a session whose own ask the human parked waits on the human's later step: NEEDS, never STALLED, and its window reopens on the answer (ar-7872)" {
  # 2026-11-29 06:55: parks moved dotfiles-agent-29, -55 and platform-agent-3 to STALLED for about an hour, so they
  # counted as stalled time (fleet-bench counts STALLED samples only): pending_asks dropped a parked ask.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/demo"
  echo wip > "$SANDBOX/wt/notes.txt"
  git -C "$SANDBOX/wt" add notes.txt
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q -m 'more work'
  # negative control: no ask, a commit after the merged PR left idle an hour is STALLED
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  # its own ask, parked until a later date: still its ask, and the reason says parked
  printf 'id: Pk1\nstatus: pending\nsession: s1\nclaude_session: sid-9\nparked_until: 2999-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/Pk1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .reason <<<"$output")" = "1 pending ask(s) parked for the human's later step" ]
  [ "$(jq -r .asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Pk1' ]
  [ "$(jq -r .parked_asks <<<"$output")" = 1 ]
  # negative control: the same ask unparked is a plain pending ask
  sed -i '/^parked_until: /d' "$ASK_ROOT/demo/Pk1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  [ "$(jq -r .parked_asks <<<"$output")" = 0 ]
  # one parked and one not: the human owes an answer now, so the reason is a plain pending one
  printf 'id: Pk2\nstatus: pending\nsession: s1\nclaude_session: sid-9\nparked_until: 2999-01-01T00:00:00Z\n' > "$ASK_ROOT/demo/Pk2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '2 pending ask(s)' ]
  # answered, both: the unlanded commit is STALLED again
  sed -i 's/^status: pending/status: answered/' "$ASK_ROOT/demo/Pk1.md" "$ASK_ROOT/demo/Pk2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
}

@test "end to end: a quiet session whose running item waits on its own ask closes; an ask for another item keeps it" {
  # 2026-12-23: 12 sessions sat open up to 6 days. The item read running here, which kept the window, and it leaves
  # running/ only once the window closes.
  PANEL_IDLE_S=9000 clean_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  queue_item running lab:s1
  local a="$ASK_ROOT/apociseum/Wa1.md"
  printf 'id: Wa1\nstatus: pending\ntask: fix-wave-save\nsession: s1\nclaude_session: sid-9\n' > "$a"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r '.blockers[-1]' <<<"$output")" = 'its item fix-wave-save waits on ask Wa1' ]
  [ "$(jq -r .close.verdict <<<"$output")" = now ]
  # negative control: filed for another item, reap would end this one as failed, so the window stays
  sed -i 's/^task: .*/task: other-item/' "$a"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '.blockers[-1]' <<<"$output")" = 'its item fix-wave-save is running here' ]
  [ "$(jq -r .close.verdict <<<"$output")" = keep ]
}

@test "end to end: a session that joined an ask a queued item holds still waits on it; the hand-over leaves only a joiner its ask (ar-5878)" {
  # 2026-12-02: razer ucp-3993 joined Qk1a5F (agent-ask attach_session), which home-config-agent-2 posted and its queued
  # item held through ask:Qk1a5F=ssh+token; the ar-764 hand-over took the ask from every waiter, so it read STALLED 4.5h.
  landed_fixture
  export ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/home-config" "$HOME/.agent/queue/queued"
  local hold="$HOME/.agent/queue/queued/20261202-100000-hc-p2.md"
  # hold_item <sessions>: the poster's next phase, queued behind Jn1
  hold_item() {
    printf 'slug: hc-p2\nproject: home-config\nmode: oneshot\npriority: high\ntags: ask:Jn1=ssh+token\nfrom: human\nagent: claude\nqueued: 2026-12-02T10:00:00Z\nsessions: %s\n---\nland PR 1922\n' "$1" > "$hold"
  }
  printf 'id: Jn1\nstatus: pending\nsession: hc-agent-2\nclaude_session: sid-poster\nclaude_session: sid-9\n' > "$ASK_ROOT/home-config/Jn1.md"
  hold_item sid-poster
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .asks <<<"$output")" = 1 ]
  [ "$(jq -r '.blockers[0]' <<<"$output")" = 'open ask Jn1' ]
  # negative control: this session posted it, so the queued item took it over
  printf 'id: Jn1\nstatus: pending\nsession: s1\nclaude_session: sid-9\nclaude_session: sid-late\n' > "$ASK_ROOT/home-config/Jn1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  [ "$(jq -r .own_asks <<<"$output")" = 1 ]
  # negative control: a joiner whose own run is a session of the holding item handed it over too
  printf 'id: Jn1\nstatus: pending\nsession: hc-agent-2\nclaude_session: sid-poster\nclaude_session: sid-9\n' > "$ASK_ROOT/home-config/Jn1.md"
  hold_item 'sid-poster sid-9'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .asks <<<"$output")" = 0 ]
  # handed_asks itself, a sibling's ask and a row with no session id: facts.rs
}

@test "end to end: a fleet worker's row joins its running item, which records the bare server:session, by session id (ar-5878)" {
  # 2026-12-02: every razer row read moved: on its own running item (session: lab:unity-core-playground-agent-3 against
  # the row's razer-laptop@lab:...), so the asks and plan of that item went unread.
  landed_fixture
  worker_ssh
  queue_item running lab:s1
  local f="$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  sed -i '/^---$/i sessions: sid-9' "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  [ -n "$w" ]
  assert_equal "$(jq -r '.item | if type == "object" then .is else . end' <<<"$w" | cut -d: -f1)" own
  # negative control: an item whose sessions: lack this id is not the worker's, though its server:session matches
  sed -i 's/^sessions: .*/sessions: sid-other/' "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  refute [ "$(jq -r '.item | if type == "object" then .is else . end' <<<"$w" | cut -d: -f1)" = own ]
}

@test "end to end: a red PR on a red base that another live item claims waits on that item, not STALLED CI red (ar-1513)" {
  # platform#1493 sat red behind develop's Android E2E red while fix-ci-android-mobile-e2e-red-on-develop worked it.
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache"
  local tip repo q="$HOME/.agent/queue"
  tip="$(git -C "$SANDBOX/wt" rev-parse origin/main)"
  # A ref names <owner>/<repo>, which the sandbox path (with its space) is not: the clone reads as a GitHub one.
  git -C "$SANDBOX/wt" remote set-url origin https://github.com/o/r.git
  repo=o/r
  owner() { # owner <state> <pr: list>: item fix-base, on another session, recording <pr: list>
    rm -rf "$q/running/"*fix-base.md "$q/done"; mkdir -p "$q/$1"
    printf 'slug: fix-base\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T09:00:00Z\nsession: lab:s2\npr: %s\n---\nfix the base\n' \
      "$2" > "$q/$1/20261103-090000-fix-base.md"
  }
  queue_item running lab:s1
  ledger main "[$(r Tests failure "$tip" 1)]"
  open_pr FAIL - Tests.yml
  owner running "${repo^^}#9 $repo#12"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  session="$(jq -c 'select(.bucket != "NIGHTLY")' <<<"$output")"
  [ "$(jq -r .bucket <<<"$session")" = WORKING ]
  [ "$(jq -r .reason <<<"$session")" = 'PR #9 waiting on base red, owned by fix-base' ]

  # negative controls, each STALLED CI red: the PR is red on a workflow the base has green, alone or beside
  # the base's own (ar-13022)
  local reds
  for reds in Lint.yml Tests.yml,Lint.yml; do
    open_pr FAIL - "$reds"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  done
  open_pr FAIL - Tests.yml

  # and: the base is green, the owner is done, the only claim is the
  # session's own item, no item claims the PR
  ledger main "[$(r Tests success "$tip" 1)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  ledger main "[$(r Tests failure "$tip" 1)]"
  owner done "$repo#9"
  printf 'status: ok\nfinished: 2026-11-03T12:00:00Z\n' | sed -i '/^session:/r /dev/stdin' "$q/done/20261103-090000-fix-base.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  rm -rf "$q/done"
  sed -i "s|^session: lab:s1\$|session: lab:s1\npr: $repo#9|" "$q/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
  queue_item running lab:s1
  owner running "$repo#12"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = 'PR #9 CI red' ]
}

@test "close --self on a fleet worker: an item requeued here since the holder read it reads moved, not running here (ar-8986)" {
  rm -f "$SANDBOX/lease-held"
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state" "$HOME/.agent/queue/running"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  printf 'slug: hc-q\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T08:00:00Z\nstarted: 2026-12-11T08:10:00Z\nsession: lab:demo-agent-1\nsessions: sid-w\n---\nfix q\n' \
    > "$HOME/.agent/queue/running/20261211-080000-hc-q.md"
  # The holder read the item running here, before this worker's requeue reached its queue store (ar-8865).
  jq -nc --argjson t "$now" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "STALLED", pr: "-", blockers: ["its item hc-q is running here"]}]}' > "$f"
  # NEGATIVE CONTROL: while the queue here still reads it running, the holder's blocker holds.
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-q is running here"
  "$SANDBOX/bin/agent-queue" move hc-q queued >/dev/null
  [ "$("$SANDBOX/bin/agent-queue" show hc-q --json | jq -r .state)" = queued ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
  # So is the holder's "still open" wording for the same item (every phase done or queued).
  jq -c '.sessions[0].blockers = ["its item hc-q is still open with every phase done or queued"]' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
}

@test "close --self on a fleet worker: an item parked on an ask here, or running on a peer host, is not running here (ar-8936)" {
  # 2026-12-10: verify-tr-605-3-t2 on razer-laptop moved its item off running (parked on an ask) and close --self read
  # "keep: work left here: its item verify-tr-605-3-t2 is running here" from the holder's older row.
  rm -f "$SANDBOX/lease-held"
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state" "$HOME/.agent/queue/running"
  local f="$SANDBOX/state/state.json" now item="$HOME/.agent/queue/running/20261211-080000-hc-w.md"; now="$(date +%s)"
  worker_ssh
  printf 'slug: hc-w\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T08:00:00Z\nstarted: 2026-12-11T08:10:00Z\nsession: lab:demo-agent-1\nsessions: sid-w\nhost: razer-laptop\n---\nfix w\n' > "$item"
  jq -nc --argjson t "$now" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "STALLED", pr: "-", blockers: ["no plan file and nothing merged", "its item hc-w is running here"]}]}' > "$f"
  # NEGATIVE CONTROL: running here on this host, the holder's blocker holds.
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-w is running here"
  # an item parked on an ask is queued (its ask: tag is not what this reads)
  "$SANDBOX/bin/agent-queue" move hc-w queued >/dev/null
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r .state)" = queued ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_line --index 0 "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
  # Running again with a host: that names a peer while this session is still its newest claimant: a name that
  # differs, never a hand-off, so the blocker holds (fail closed).
  "$SANDBOX/bin/agent-queue" move hc-w running >/dev/null
  local run_item; run_item="$(ls "$HOME/.agent/queue/running/"*-hc-w.md)"
  sed -i '/^---$/i host: cachyos-x8664-main' "$run_item"
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r '"\(.state) \(.host) \(.sessions)"')" = "running cachyos-x8664-main sid-w" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-w is running here"
  # A newer session on that peer took it up: the peer holds it, not this session.
  sed -i 's/^sessions: .*/sessions: sid-w sid-peer/' "$run_item"
  [ "$("$SANDBOX/bin/agent-queue" show hc-w --json | jq -r '"\(.state) \(.host) \(.sessions)"')" = "running cachyos-x8664-main sid-w sid-peer" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_line --index 0 "now: quiet 0m, nothing to land"
  refute_output --partial "running here"
}

