#!/usr/bin/env bats
# A part of fleet_dispatch_start_brief.bats (see its header), split so each part fits one shard (ar-8486).

load 'common'


@test "start --brief of a started row whose cancelled item a live item replaced is refused naming both, and files nothing" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  agent-queue drop gm-1 --why 'superseded' >/dev/null 2>&1
  agent-queue add --project game --slug other --from board:game:gm-1 'tidy the loader again' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'row gm-1 is started, its queue item gm-1 is done cancelled, and queue item other works it'
  assert_not_called 'wt new'
  [ -z "$(qitem queued gm-1)$(qitem running gm-1)" ] || fail "filed a fresh item beside the live one"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/running/ 2>/dev/null)" ] || fail "an item is running"
}


@test "a row left started by a failed item restarts only by start --brief: the board's Start still refuses it, and a queued item of the row is refused by name" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'row gm-1 is started and its queue item gm-1 is queued, so no fresh item is filed'
  agent-queue move gm-1 done --status failed >/dev/null 2>&1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_failure
  assert_output --partial 'row no longer open: gm-1'
  [ -z "$(qitem queued gm-1)" ] || fail "the board's Start filed an item for a started row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  grep -qF 'AGENT_QUEUE_ITEM=gm-1' "$NOTES_FIXTURE/cmd" || fail "the session does not know its item"
  assert_equal "$(agent-queue show gm-1 --json | jq -r .state)" running
}


# 2026-11-22 (ar-4654): a red's row whose item closed ok with no PR sat started 72h with no owner.
@test "promote --restart files a fresh item for a row its item closed ok with no PR; one with a PR, or without --restart, is refused" {
  project game beta "$SANDBOX/repos/game"
  # the ok close closes its row (the close-row store op); the row is written after it, as one whose close failed
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  agent-queue move gm-1 done --status ok >/dev/null 2>&1
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_failure
  assert_output --partial 'row no longer open: gm-1'
  [ -z "$(qitem queued gm-1)" ] || fail "a promote without --restart filed an item for a started row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --restart --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "no fresh item for the row"
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "the row is not left started"
  # negative control: an ok item that records a PR is the orphan pass's (land_orphan), never restarted
  agent-queue add --project game --slug gm-2 --from board:game:gm-2 'fix the saver' >/dev/null
  agent-queue move gm-2 done --status ok >/dev/null 2>&1
  agent-queue set gm-2 pr=o/r#5 >/dev/null
  row game agent gm-2 '- [/] fix the saver <!-- id:gm-2 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --restart --raw '- [/] fix the saver <!-- id:gm-2 -->'
  assert_failure
  assert_output --partial 'queue item gm-2 is done ok, so no fresh item is filed'
  [ -z "$(qitem queued gm-2)" ] || fail "restarted a row whose item records a PR"
}


@test "start --brief --queue-only queues the row as a plan item with the brief as its task, and starts nothing" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-1 '- [ ] a brand kit #plan <!-- id:gm-1 -->'
  echo 'Plan this board row first' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --queue-only --project game --row gm-1 --brief "$SANDBOX/brief.md" --mode plan
  assert_success
  f=$(qitem queued gm-1); [ -n "$f" ] || fail "gm-1 was not queued"
  assert_equal "$(qfield "$f" mode)" plan
  grep -q 'Plan this board row first' "$f" || fail "the brief is not the task: $(cat "$f")"
  assert_not_called 'wt new'
  # negative control: with no brief there is nothing to queue
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --queue-only --item gm-1
  assert_failure 2
}


# 2026-12-01 (ar-7228): a loop of promotes (one per row) read the whole board three times each in fleet-dispatch's
# own code (its parent check, its sprint check, the brief), on top of the one agent-queue gate makes.
@test "a promote reads the board through promote_feed: once for the promote, none for the next inside the time to live" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader <!-- id:gm-1 -->'
  row game agent 'fix the saver' '- [ ] fix the saver <!-- id:gm-2 -->'
  row game agent 'drop the cache' '- [ ] drop the cache <!-- id:gm-3 -->'
  boards() { grep -c '^notes board --json' "$NOTES_FIXTURE/calls.log" || true; }
  local b0 b1 b2 b3
  b0=$(boards)
  DISPATCH_FEED_TTL=60 run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] tidy the loader <!-- id:gm-1 -->'
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "gm-1 was not queued"
  b1=$(boards)
  DISPATCH_FEED_TTL=60 run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] fix the saver <!-- id:gm-2 -->'
  assert_success
  [ -n "$(qitem queued gm-2)" ] || fail "gm-2 was not queued"
  b2=$(boards)
  # negative control: no time to live, every read goes to the board
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] drop the cache <!-- id:gm-3 -->'
  assert_success
  [ -n "$(qitem queued gm-3)" ] || fail "gm-3 was not queued"
  b3=$(boards)
  assert_equal "$(( (b1 - b0) - (b2 - b1) ))" 1
  assert_equal "$(( b3 - b2 ))" "$(( b1 - b0 ))"
}


# 2026-11-19: a start of an open agent row without --agent was told "row no longer open".
@test "start --brief without --agent finds an agent row on the agent board; a row on neither board is named as missing" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [ ] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'gm-1 is on the agent board'
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "row not claimed"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --row gm-9 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'gm-9 is not on either board of game'
  refute_output --partial 'no longer open'
}


# 2026-11-19: the human's "start it now" on a phase gated #after/ its stalled predecessor was refused,
# and a session edited the board file by hand to drop the gate.
@test "start --now starts a row past a pending #after/ and takes the tag off; without --now, or with an ask gate, it is refused" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): p1 $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): p3 $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): asked $T #after/gm-1 #ask/hold1/b <!-- id:gm-3 -->"
  printf '/one-shot p3\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-2 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'gm-2 waits on'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-3 --brief "$SANDBOX/brief.md" --now
  assert_failure
  assert_not_called 'wt new'
  refute grep -qF 'gm-3' "$FLEET_DISPATCH_JOURNAL"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-2 --brief "$SANDBOX/brief.md" --now
  assert_success
  [ -n "$(qitem running gm-2)" ] || fail "the gated row's item is not running"
  assert_called 'tag --remove after/gm-1 gm-2'
  grep -qF 'human start past #after/gm-1: game gm-2' "$FLEET_DISPATCH_JOURNAL" || fail "the pass past the gate was not logged"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --item gm-2 --now
  assert_failure 2
  assert_output --partial '--now starts a --row'
}


@test "promote refuses a parent an open #of/ row names, the Board tab's Start too; start --now takes one and logs it; a closed child holds nothing (ar-1836)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): the parent $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): its child $T #of/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): a parent done with $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [x] fix(game): its closed child $T #of/gm-3 <!-- id:gm-4 -->"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): the parent $T <!-- id:gm-1 -->"
  assert_failure
  assert_output --partial 'skip game: gm-1 is a parent: 1 open row(s) name it in #of/'
  assert_not_called 'ptask game --owner agent --exact start -- - [ ] fix(game): the parent'
  [ -z "$(qitem queued gm-1)" ] || fail "a parent was queued"
  # negative control: a parent whose child closed is a row like any other
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): a parent done with $T <!-- id:gm-3 -->"
  assert_success
  [ -n "$(qitem queued gm-3)" ] || fail "a parent with no open child was not queued"
  # A feed with no open_of (an old notes) is said and passes: a pass already holds on it, and a hand start must not stop.
  row game agent gm-5 "- [ ] fix(game): a parent behind an old notes $T <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): its child $T #of/gm-5 <!-- id:gm-6 -->"
  touch "$NOTES_FIXTURE/board.no_open_of"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): a parent behind an old notes $T <!-- id:gm-5 -->"
  assert_success
  assert_output --partial 'promote gm-5: no open_of from notes board --json'
  rm "$NOTES_FIXTURE/board.no_open_of"
  printf '/one-shot the parent\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md" --now
  assert_success
  [ -n "$(qitem running gm-1)" ] || fail "start --now did not take the parent"
  grep -qF 'human start past a parent: game gm-1 (1 open child row(s))' "$FLEET_DISPATCH_JOURNAL" || fail "the start past a parent was not logged"
}


@test "start --resume opens its own session on the named server running claude --resume, untagged, and leaves the sheet alone" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game \
    --server default --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "tmux -L default new-session -d -P -F #{pane_id} -s fix-crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume abc-123 --settings $REPO_ROOT/.config/claude/hand-settings.json"
  # No item from a start: the human's own conversation (a scratch send, a restore of their session).
  assert_not_called '@dispatch'
  assert_not_called 'start fix crash'
  assert_not_called 'wt new'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "touched the row"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/ 2>/dev/null)" ] || fail "a restore with no item wrote one"
}


# 2026-11-12: every restored or scratch-sent hand session came back labelled dispatch, and so
# did each window the human opened in it with Prefix+c.
@test "start --resume of a hand item (no origin) does not tag the session; the item records no origin, a scratch one keeps scratch (ar-11643)" {
  project game beta "$SANDBOX/repos/game"
  started_item mine hub:dotfiles
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session mine \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item mine
  assert_success
  assert_not_called '@dispatch'
  f=$(qitem running mine)
  # No origin: origin=resume would read as a fleet item, whose next resume carries the model pin.
  assert_equal "$(qfield "$f" session)|$(qfield "$f" origin)|$(qfield "$f" sessions)" 'default:mine||abc-123'
  # A scratch send's item keeps scratch, and only a fleet item resumed records origin=resume.
  started_item sent hub:dotfiles scratch
  started_item ran hub:dotfiles run
  for s in sent:def-456 ran:ghi-789; do
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session "${s%%:*}" \
      --cwd "$SANDBOX/repos/game" --resume "${s#*:}" --item "${s%%:*}"
    assert_success
  done
  assert_equal "$(qfield "$(qitem running sent)" origin)|$(qfield "$(qitem running ran)" origin)" 'scratch|resume'
}


@test "start --resume --prompt gives the resumed conversation its first message; without a resume it is refused" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --prompt "Answer to ask Ab12: b"
  assert_success
  assert_called "--resume abc-123 --settings $REPO_ROOT/.config/claude/hand-settings.json Answer\\ to\\ ask\\ Ab12:\\ b"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --item x --prompt hi
  assert_failure 2
  assert_output --partial 'first message of a --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --prompt "-x"
  assert_failure 2
  assert_output --partial 'cannot start with -'
}


@test "start --resume --item re-attaches the started item to the new session; a queued item or a --row is refused" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run '' 'board:game:fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'tmux -L default set-option -t =fix-crash: @dispatch game: fix-crash'
  f=$(qitem running fix-crash)
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin)" 'default:fix-crash resume'
  # --resume keeps the conversation's id, so the item claims that one: the session's own start no longer does.
  assert_equal "$(qfield "$f" sessions)" 'abc-123'

  agent-queue add --project game --slug later "later" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session s2 --cwd "$SANDBOX/repos/game" --resume x --item later
  assert_failure
  assert_output --partial 'later is queued'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --server default --session s3 \
    --cwd "$SANDBOX/repos/game" --resume x
  assert_failure
  assert_output --partial 'not --row'
  assert_not_called '-s s2 '
  assert_not_called '-s s3 '
}


@test "start runs claude on the account claude-acct picks, for a brief and for a resume" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  stub claude-acct 'echo /home/u/.claude-personal'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  # The session id is chosen at launch and claimed on the item here, before the session's preflight.
  sid=$(grep -o -- '--session-id [0-9a-f-]*' "$NOTES_FIXTURE/calls.log" | awk 'NR<=1' | cut -d' ' -f2)
  [[ "$sid" =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]] || fail "no session id in the launch: $sid"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/running/*.md)" sessions)" "$sid"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "fix-crash -c $SANDBOX/repos/game ${LAUNCH_ENV}CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --permission-mode bypassPermissions --resume abc-123"
}


@test "start hands the account's setup token to its claude as a substitution, never the token" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = token-prefix ] && { printf "CLAUDE_CODE_OAUTH_TOKEN=\"\$(claude-acct token x)\" "; exit 0; }; echo /home/u/.claude-personal'
  stub wt 'echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token x)" CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --permission-mode'
}


@test "start --resume never lands in a session that already exists on that server" {
  project game beta "$SANDBOX/repos/game"
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session dotfiles --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_failure
  assert_output --partial 'already exists on default'
  assert_not_called 'new-session'
  assert_not_called 'set-option'
}


@test "start takes --server only for a resume: a new session goes to the agent world" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [ ] fix crash'
  printf 'brief\n' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --server hub --brief "$SANDBOX/brief.md"
  assert_failure 2
  assert_output --partial '--server is for --resume'
  assert_not_called 'wt new'
}


@test "start refuses to guess when no world declares @agents" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [ ] fix crash'
  printf 'brief\n' > "$SANDBOX/brief.md"
  rm "$HOME/.config/tmux-servers/lab.conf"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --brief "$SANDBOX/brief.md"
  assert_failure 1
  assert_output --partial 'no world declares @agents'
  assert_not_called 'wt new'
}


@test "start refuses a call that is not exactly one launch" {
  printf 'brief\n' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row r
  assert_failure
  assert_output --partial 'exactly one of --brief, --item or --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row r --brief "$SANDBOX/brief.md" --resume x
  assert_failure
  assert_output --partial 'exactly one of --brief, --item or --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'needs the --row'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --resume x --cwd "$SANDBOX"
  assert_failure
  assert_output --partial 'needs --session and --cwd'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project
  assert_failure
  assert_output --partial '--project needs a value'
  assert_not_called 'wt new'
  assert_not_called 'new-session'
}


@test "fill --dry-run lists ready picks then unjudged rows, and never judges, claims or launches" {
  game_ready
  row game human 'add a new map' "- [ ] add a new map $T"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_success
  assert_line --index 0 'ready     game (beta) human, board, fix crash on load, high: fix crash on load [board, #high, beta]'
  assert_line --index 1 'unjudged  game (beta) human: add a new map'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run --json
  assert_equal "$(jq -r '"\(.state) \(.key)"' <<<"$output" | paste -sd, -)" 'ready fix crash on load,unjudged add a new map'
  assert_not_called 'judge called'
  assert_not_called 'wt new'
  assert_not_called 'start '
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/ 2>/dev/null)" ] || fail "fill --dry-run queued an item"
}


# ar-545: on 2026-11-06 dispatch was held and every start was a hand, plan or after: start, which
# defaulted to opus (35 opus items to 5 sonnet). The pick lives in start_session, so every start gets it.
@test "a hand start with no --model starts the model-lane pick and logs the run" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'model-lane classify Fix the menu sides --floor sonnet'
  assert_called 'claude --model sonnet'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane sonnet --by rule --picked sonnet --ran sonnet'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" origin) $(qfield "$f" lane_run)" 'sonnet hand run-8'
}


# ar-617: the Queue table's SIZE column reads the item, not the board, so start writes the size the
# task's #size/ tag gives next to account= and model=, in any case as row_tags::size reads it; an
# unsized item gets no size line.
@test "start --item writes size= from the task's #size/ tag, and none for an unsized item" {
  game_ready
  agent-queue add --project game --slug sized "Fix the menu sides #size/M" >/dev/null
  agent-queue add --project game --slug plain "Fix the menu top" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item sized
  assert_success
  assert_equal "$(qfield "$(qitem running sized)" size)" m
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item plain
  assert_success
  ! grep -q '^size:' "$(qitem running plain)" || fail "wrote a size for an unsized item"
}


@test "a hand start whose model-lane fails starts opus and logs nothing" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'model-lane classify'
  assert_called 'claude --model opus'
  assert_not_called 'model-lane log'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)" opus
  [ -z "$(qfield "$f" lane_run)" ] || fail "stamped a run that was never logged"
}


# ar-10375: classify exits 3 with no fallback row on a host with no gateway key, so the start names it in the journal.
@test "a hand start whose model-lane has no gateway key starts opus and says so in the journal" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; exit 3'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'claude --model opus'
  assert_not_called 'model-lane log'
  grep -q '^queue item fix-menu starts with no lane pick: model-lane classify has no gateway key on this host' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the missing key"
}


@test "an explicit --model wins over the lane: no classify, no log" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --model opus
  assert_success
  assert_called 'claude --model opus'
  assert_not_called 'model-lane'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)" opus
  [ -z "$(qfield "$f" lane_run)" ] || fail "stamped a run for a model the human chose"
}


@test "a claude item's effort and never-run model reach claude as --effort and --model; an effort claude does not take refuses the start" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue set fix-menu agent=claude model=haiku effort=maximum >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_failure 2
  assert_output --partial "effort 'maximum' is not one claude takes"
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "a refused item left the queue"
  agent-queue set fix-menu effort=max >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'claude --model haiku --effort max'
  # A pin is the lane's own model: no classify, no lane run logged.
  assert_not_called 'model-lane'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" lane_run)" 'haiku '
  # A model a start recorded (the item has sessions) is no pin unless that start ran it as one (pin:),
  # so a requeued item the lane picked for is picked afresh.
  assert_equal "$(dispatch_store claude-pin <<<'{"model": "haiku", "sessions": "s1"}')" ''
  assert_equal "$(dispatch_store claude-pin <<<'{"model": "haiku", "sessions": "s1", "pin": "1"}')" 'haiku'
  assert_equal "$(dispatch_store claude-pin <<<'{"agent": "codex", "model": "sol"}')" ''
}


@test "an item pinned to sonnet and requeued after an oom kill or a validate fail restarts on sonnet, as its first start did (ar-10913)" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue set fix-menu model=sonnet >/dev/null
  # the lane would pick opus: what P240 and P222 restarted on
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"opus\",\"by\":\"rule\",\"model\":\"opus\",\"dispatch_model\":\"opus\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'claude --model sonnet'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" pin)" 'sonnet 1'
  [ -n "$(qfield "$f" sessions)" ] || fail "the start claimed no session"
  for cause in lost reject; do
    # lost with oom: is reap's oom requeue (settle.sh); reject is a validate fail verdict's
    agent-queue move fix-menu queued --cause "$cause" >/dev/null
    [ "$cause" != lost ] || agent-queue set fix-menu oom=razer >/dev/null
    : > "$NOTES_FIXTURE/calls.log"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
    assert_success
    assert_called 'claude --model sonnet'
    run grep -c 'claude --model opus' "$NOTES_FIXTURE/calls.log"
    assert_output 0
    assert_not_called 'model-lane classify'
    f=$(qitem running fix-menu)
    assert_equal "$(qfield "$f" model) $(qfield "$f" pin)" 'sonnet 1'
  done
  # NEGATIVE CONTROL: a model the lane picked is no pin, so its requeue is picked afresh and records none
  agent-queue add --project game --slug fix-side --priority high "Fix the side menu" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-side
  assert_success
  assert_called 'model-lane classify Fix the side menu'
  f=$(qitem running fix-side)
  assert_equal "$(qfield "$f" model) $(qfield "$f" pin)" 'opus '
  agent-queue move fix-side queued --cause lost >/dev/null
  assert_equal "$(dispatch_store claude-pin <<<"$(agent-queue show fix-side --json)")" ''
}


@test "a claude item's context reaches claude as its launch flags; an unknown context, or one under a lane sandbox, refuses the start" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue set fix-menu agent=claude model=haiku effort=low context=bare >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_failure 2
  assert_output --partial "context 'bare' is not one a claude start takes (full, domain, minimal)"
  agent-queue set fix-menu context=minimal >/dev/null
  # Every hook off would drop the sandbox's own hooks, so a sandboxed fleet refuses the condition.
  DISPATCH_SANDBOX_PROFILE=strict run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_failure 2
  assert_output --partial "turns every hook off, which lane sandbox 'strict' would not survive"
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "a refused item left the queue"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'claude --model haiku --effort low --setting-sources local --disable-slash-commands --settings \{\"disableAllHooks\":true,\"skipDangerousModePermissionPrompt\":true\} --disallowedTools'
}


@test "start --resume of a claude item resumes on the model its start ran, at the item's effort" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  agent-queue set fix-crash model=haiku effort=high >/dev/null
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'claude --model haiku --effort high'
  assert_called '--resume abc-123'
  assert_not_called '--settings'   # a fleet item stays on the shared compaction window
}


@test "no start or resume sets a compaction window, even with a stale knob in the environment or a stale arm on the item" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-$$"'
  # fix-save's slug cksum is odd: the deleted A/B put it on the 130000 arm.
  agent-queue add --project game --slug fix-save --priority high "Fix the save" >/dev/null
  DISPATCH_COMPACT_WINDOW=130000 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-save
  assert_success
  assert_called 'claude --model'
  assert_not_called 'CLAUDE_CODE_AUTO_COMPACT_WINDOW'
  assert_equal "$(qfield "$(qitem running fix-save)" compact_window)" ''
  # An item an A/B start recorded keeps its header, and its resume still runs on the setting.
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  # A header line written as the A/B wrote it: agent-queue set no longer takes the key.
  sed -i '0,/^---$/s//compact_window: 130000\n---/' "$AGENT_QUEUE_DIR/running/20261103-100000-fix-crash.md"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called '--resume abc-123'
  assert_not_called 'CLAUDE_CODE_AUTO_COMPACT_WINDOW'
}


@test "start --item waits for the new claude's mode footer, answering a trust prompt, and says when it never shows" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = trust ] && { echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; exit "$(cat "$NOTES_FIXTURE/trust.rc" 2>/dev/null || echo 0)"; }; exit 0'
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug p --mode plan "plan p"
  start_session --item a >/dev/null || fail "start a"
  echo 1 > "$NOTES_FIXTURE/trust.rc"
  run start_session --item p
  assert_success
  assert_output --partial 'game-agent-1: claude did not show "plan mode on"; look at its pane'
  assert_called 'claude-acct trust lab =game-agent-1: bypass permissions on'
  assert_called 'claude-acct trust lab =game-agent-1: plan mode on'
  [ -n "$(qitem running p)" ] || fail "p is running even when its footer never showed"
}


@test "start --item with a map that states no ready for claude says so, waits on no pane, and still starts the item" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = trust ] && echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; exit 0'
  echo '{"harnesses": {"claude": {}}}' > "$HOME/.config/agentctl/harnesses.json"
  agent-queue add --project game --slug a "do a"
  run start_session --item a
  assert_success
  assert_output --partial "start: claude's ready is unknown, so its pane is not waited on: it states no ready (ready in $HOME/.config/agentctl/harnesses.json)"
  assert_not_called 'claude-acct trust'
  [ -n "$(qitem running a)" ] || fail "a is not running"
}


@test "start --item refuses an item that is not queued, and a failed launch leaves it queued" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  stub wt 'exit 1'
  run start_session --item a
  assert_failure
  [ -n "$(qitem queued a)" ] || fail "a left queued/"
  run start_session --item nope
  assert_failure
  assert_output --partial 'no queue item: nope'
}


@test "start --item refuses a queued item whose hold is pending before it opens a session (ar-3260)" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug first "do first"
  legacy second "after: first" --project game "do second"
  run start_session --item second
  assert_failure
  assert_output --partial 'start: second waits on after first'
  assert_not_called 'wt new'
  [ -n "$(qitem queued second)" ] || fail "second left queued/"
}


@test "a started session's launch line labels its spans with the project and queue item" {
  # A pane gets the tmux server's environment, so only the launch line can say this; off the LAN
  # the snippet defines nothing, and every other start test here runs that way.
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  stub getent 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'OTEL_RESOURCE_ATTRIBUTES='
  assert_called 'project=game'
}


@test "a started session's launch line exports telemetry and drops a parent Claude session's identity" {
  # The pane runs no rc file and gets the tmux server's environment; a server started from inside a
  # Claude session held no endpoint and that session's id and flags (16 of 16 queue sessions, 2026-11-08).
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub getent 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
  assert_called 'OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=cumulative'
  assert_called '-u CLAUDE_CODE_SESSION_ID'
  assert_called '-u CLAUDE_CODE_SESSION_ATTENDED'
}


@test "off the LAN a started session's launch line exports no telemetry, and still drops the parent's identity" {
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub getent 'exit 2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called '-u CLAUDE_CODE_SESSION_ID'
  assert_not_called 'OTEL_'
}


@test "start --resume --window opens a window of a live session, keeps a plan mode, and leaves its label alone" {
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "new-window -d -P -F #{pane_id} -t =dotfiles: -n crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode plan --allow-dangerously-skip-permissions --resume abc-123"
  assert_not_called 'new-session'
  assert_not_called 'set-option'
}


# ar-70: on 2026-11-03 a hand resume of an unapproved plan item came back in bypass with no item.
@test "start --resume with no --item finds the item that lists the conversation, and a plan item with no mode on record stays in plan" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  CLAUDE_CODE_SESSION_ID=conv-plan agent-queue add --project game --running --mode plan --slug plan-work "plan work" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session planned \
    --cwd "$SANDBOX/repos/game" --resume conv-plan
  assert_success
  assert_called "-c $SANDBOX/repos/game AGENT_QUEUE_ITEM=plan-work AGENT_QUEUE_SID=conv-plan ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode plan --allow-dangerously-skip-permissions --resume conv-plan"
  # The session filed its own item (no origin): a hand session, so no @dispatch label.
  assert_not_called '@dispatch'
  f=$(qitem running plan-work)
  assert_equal "$(qfield "$f" session)|$(qfield "$f" origin)" 'default:planned|'

  # Once the transcript shows the plan approved, the resume goes on in the mode it ran in.
  transcript conv-plan '{"permissionMode":"plan"}
{"permissionMode":"bypassPermissions"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session planned2 \
    --cwd "$SANDBOX/repos/game" --resume conv-plan
  assert_success
  assert_called "AGENT_QUEUE_ITEM=plan-work AGENT_QUEUE_SID=conv-plan ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode bypassPermissions --resume conv-plan"
}


# ar-7352: last_mode globbed only ~/.claude/projects, so a conversation run on an account with its own
# projects dir (not a link to ~/.claude's) reopened in bypassPermissions, not its last mode.
@test "start --resume reopens a conversation in its last mode when its transcript is under another account's dir" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  mkdir -p "$HOME/.claude-acct2/projects/p"
  printf '%s\n' '{"permissionMode":"bypassPermissions"}' '{"type":"permission-mode","permissionMode":"plan"}' > "$HOME/.claude-acct2/projects/p/conv-acct2.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-acct2
  assert_success
  assert_called "claude --permission-mode plan --allow-dangerously-skip-permissions --resume conv-acct2"
}


@test "start --resume refuses a conversation still running, and takes the newest of two items that list one (ar-2676)" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-live"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-live
  assert_failure
  assert_output --partial 'conv-live is still running'

  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug one "one" >/dev/null
  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug two "two" >/dev/null
  touch -d '1 hour ago' "$(qitem running one)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s2 \
    --cwd "$SANDBOX/repos/game" --resume conv-two
  assert_success
  assert_called "AGENT_QUEUE_ITEM=two "

  # A queue that cannot answer (none installed) resumes with no item.
  stub agent-queue 'echo "agent-queue: command not found" >&2; exit 127'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s3 \
    --cwd "$SANDBOX/repos/game" --resume conv-two
  assert_success
  assert_called "-s s3 -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume conv-two"
}


@test "start --resume --window makes the session when it is not there yet, named as asked" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "new-session -d -P -F #{pane_id} -s dotfiles -n crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume abc-123"
}


# 2026-11-21: a world restore made hub:dotfiles with an agent's window first, tagged the session, and
# Prefix+w showed every window of it [dispatch], the human's own included.
@test "start --resume --window of an agent item tags the window it opened, never the session" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run '' 'board:game:fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'tmux -L default set-option -w -t =dotfiles: @dispatch game: fix-crash'
  assert_not_called 'set-option -t =dotfiles: @dispatch'
  # Joined into the live session, the window still gets its own label.
  : > "$NOTES_FIXTURE/calls.log"
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  printf '%%42\n' > "$NOTES_FIXTURE/tmux.new_pane"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  # The pane new-window opened, not =dotfiles: (the session's active window, maybe the human's).
  assert_called 'tmux -L default set-option -w -t %42 @dispatch game: fix-crash'
  assert_not_called 'set-option -t =dotfiles: @dispatch'
}


# ar-7240: one door from board to queue. `agent-queue add --row` without --running queues nothing and names
# this form, so a row is queued by its id through the same promote as the Board tab's Start (--raw).
# ar-12064: ten items sat queued up to 11 days behind files other items changed, which the pass skipped and no reap returned.
@test "promote leaves a row on its board while other work has a file it names, and a queued one goes back at a reap; it queues once the holder is gone (ar-12064)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): edit lib/a.sh to drop x $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): edit lib/b.sh to drop x $T <!-- id:gm-2 -->"
  task_item first '' queued game 'fix lib/a.sh'
  # A pass's promote, with no hand in it.
  pass_row() { jq -cn --arg k "$1" --arg t "$2" '{profile: "bnb", project: "game", owner: "agent", key: $k, text: $t}' | dispatch_store promote-row; }
  a="- [ ] fix(game): edit lib/a.sh to drop x $T <!-- id:gm-1 -->"
  run pass_row gm-1 "$a"
  assert_failure
  assert_output --partial 'skip game: gm-1: waits on file lib/a.sh, which first changes'
  assert_not_called 'ptask game --owner agent --exact start -- - [ ] fix(game): edit lib/a.sh'
  # NEGATIVE CONTROL: a row that names another file.
  run pass_row gm-2 "- [ ] fix(game): edit lib/b.sh to drop x $T <!-- id:gm-2 -->"
  assert_success
  # One queued before the check returns to its row; the item it waits on has no row, so that one stays.
  agent-queue add --project game --slug late "edit lib/a.sh as well" >/dev/null
  agent-queue set late row=game:gm-1 >/dev/null
  run cmd_reap
  assert_success
  grep -qF 'reap: held item late returned to its board row (file lib/a.sh, which first changes)' "$FLEET_DISPATCH_JOURNAL" || fail "the blocked item was not returned"
  [ -n "$(qitem queued first)" ] || fail "the item that has the file left the queue"
  agent-queue drop first --why "not needed" >/dev/null
  run pass_row gm-1 "$a"
  assert_success
}

@test "a row a person promotes is queued past a file lock, and no reap sends it back (ar-12064)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): edit lib/a.sh to drop x $T <!-- id:gm-1 -->"
  task_item first '' queued game 'fix lib/a.sh'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --row gm-1
  assert_success
  [[ " $(qfield "$(qitem queued gm-1)" tags) " == *' past-files '* ]] || fail "the item is not marked: $(cat "$(qitem queued gm-1)")"
  run cmd_reap
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "the reap returned what a person queued"
}

@test "promote --row queues a row by its id as --raw does; an id not on the board, or both forms, is refused" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader <!-- id:gm-1 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --row GM-1
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "gm-1 was not queued"
  # NEGATIVE CONTROL: an id the board does not have queues nothing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --row gm-9
  assert_failure
  assert_output --partial 'gm-9 is not on the game agent board'
  [ -z "$(qitem queued gm-9)" ] || fail "an id not on the board was queued"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --agent --row gm-1 --raw '- [ ] tidy the loader <!-- id:gm-1 -->'
  assert_failure 2
  assert_output --partial 'not both'
}
