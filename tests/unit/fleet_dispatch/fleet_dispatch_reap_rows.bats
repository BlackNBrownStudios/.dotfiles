#!/usr/bin/env bats
# fleet-dispatch, reap: the row of an ended item (merge proof, orphans, shared sessions) and the ask and #after gates it settles.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.

load 'common'

# settle_fixture -- asks and stubs for the settle_answered_gates tests: agent-ask show reads the ask
# file, agent-hold logs each call and `show` succeeds only for a hold named in $HELD.
settle_fixture() {
  project game beta "$SANDBOX/repos/game"
  local d="$HOME/.agent/asks/game"
  mkdir -p "$d"
  # ask <id> <status> <by> <kind> <judge_type> <answer>
  ask() { printf 'id: %s\nstatus: %s\nanswered_by: %s\nkind: %s\njudge_type: %s\nanswer: %s\nquestion: q?\n' "$@" > "$d/$1.md"; }
  ask hold1 answered human question proceed_or_hold 'a: keep it held until I say #now'
  ask skip1 answered human question credential_or_account 'b: skip it for now'
  ask mint1 answered human question credential_or_account 'b: mint a new key'
  ask appr1 answered human approval '' 'b: not yet'
  ask judge1 answered judge question credential_or_account 'b: skip it'
  # a pick as agent-ask stores it: the bare slug, its meaning in option_notes (gbLMPs, ar-4665)
  ask slug1 answered human question human_physical_action 'b'
  printf 'options: a|b\noption_notes: I wore it, run the check|skip the live check for now\n' >> "$d/slug1.md"
  ask slug2 answered human question proceed_or_hold 'B (human: the new board first)'
  printf 'options: a|b\noption_notes: go ahead|wait for the new board, do not drop it\n' >> "$d/slug2.md"
  ask gone1 cancelled '' question credential_or_account ''
  printf 'closed_reason: superseded by #later\n' >> "$d/gone1.md"
  ask gone2 cancelled '' question credential_or_account ''
  printf 'closed_reason: joined hold1: the same question\n' >> "$d/gone2.md"
  ask gone3 cancelled '' question credential_or_account ''
  printf 'closed_reason: joined nope99: the same question\n' >> "$d/gone3.md"
  printf 'context: %s\n' 'Re-posed by fleet-dispatch: ask old1 was cancelled (stale) before anyone answered it.' >> "$d/gone3.md"
  ask gone4 cancelled '' question credential_or_account ''
  printf 'closed_reason: duplicate of hold1: the human answered "b: keep it held" on row gm-1 after this was asked\n' >> "$d/gone4.md"
  ask gate1 cancelled '' gate '' ''
  printf 'options: approve|hold\noption_notes: \nclosed_reason: stale\n' >> "$d/gate1.md"
  # post writes a pending ask rep<N> (a decision sheet sheet<N>) from its flags and prints its id, as the real one does
  sheet_asks
  stub agent-hold 'echo "agent-hold $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != show ] || [[ " ${HELD:-} " == *" $2 "* ]]'
}

# rerun_item <status> -- a later run of fix-crash under the same slug, ended <status> with no PR and
# finished after the landed one, so agent-queue show reads it, not the item that landed.
rerun_item() {
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -e 's/^status: .*/status: '"$1"'/' -e '/^pr: /d' -e '/^merged: /d' -e 's/^outcome: .*/outcome: '"$1"'/' -e 's/^finished: .*/finished: 2099-01-01T00:00:00Z/' "$f" > "${f%/*}/20991231-000000-fix-crash.md"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.status, .pr // ""] | join("|")')" "$1|"
}

@test "reap: an item with one PR per repo closes its row on its first PR's merge proof" {
  # NEGATIVE CONTROL: the whole list as one ref gave merge_proof "pr 9" and a two-sha commit, so no proof.
  landed_item MERGED 'o/game#12 o/tools#9'
  agent-queue set fix-crash "merged=$OID 1111111111111111111111111111111111111111" >/dev/null
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
}

@test "reap: an item whose PR is in another of the project's repos proves its commit in that repo's checkout" {
  # NEGATIVE CONTROL: proved in the project's own checkout (game), the tools commit read
  # "evidence ... is not a commit in .../repos/game" and the row stayed started every pass (ar-965).
  landed_item MERGED 'o/tools#9'
  git init -q --bare "$SANDBOX/tools.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/tools"
  git -C "$SANDBOX/repos/tools" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "tools fix (#9)"
  git -C "$SANDBOX/repos/tools" remote add origin "$SANDBOX/tools.git"
  git -C "$SANDBOX/repos/tools" push -q origin HEAD:main
  TOID=$(git -C "$SANDBOX/repos/tools" rev-parse HEAD)
  jq --arg d "$SANDBOX/repos/tools" '.trackers.tools = {repo: "tools"} | .paths[$d] = "tools"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/map.next"
  mv "$SANDBOX/map.next" "$DISPATCH_PROJECT_MAP"
  agent-queue set fix-crash "merged=$TOID" >/dev/null
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/tools#9 commit:${TOID:0:12}"
}

@test "reap: an item whose PR names a repo with no checkout leaves its row started" {
  landed_item MERGED 'o/tools#9'
  agent-queue set fix-crash "merged=$OID" >/dev/null
  run cmd_reap
  refute_output --partial 'closed game'
  grep -qF 'no merge proof: no checkout of the repo o/tools#9 names' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
}

@test "reap: a done item's open PR keeps its row started past the orphan grace" {
  landed_item OPEN
  orphan_seen game 'fix crash' 73
  run cmd_reap
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row lost its start"
}

@test "reap: a done item's PR closed unmerged leaves the row to the orphan timer" {
  landed_item CLOSED
  orphan_seen game 'fix crash' 73
  run cmd_reap
  assert_output --partial 'un-started game: fix crash'
}

@test "reap: a bare pr: reads the project's checkout and counts a PR whose body has the item's stamp" {
  bare_pr $'Summary\r\nItem: fix-crash\r\nTask: gm-1'
  run cmd_reap
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR 12 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merged)" "$OID"
  grep -q "^gh pr view 12 .* in $SANDBOX/repos/game$" "$NOTES_FIXTURE/calls.log" || fail "not read from the project's checkout"
}

@test "reap: a bare pr: whose PR stamps another item, even one this slug prefixes, never closes the row" {
  bare_pr $'Summary\nItem: fix-crash-two'
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.merged // "none"')" none
}

@test "reap: a row an active item names, and a human-lane row the human started by hand, are never orphans" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-2 '- [/] linked <!-- id:gm-2 -->'
  row game human 'mine' '- [/] the human is on it'
  started_item linked lab:game-agent-9 '' '' 'board:game:gm-2' queued
  sed -i 's/^lane: human$/lane: agent/' "$AGENT_QUEUE_DIR"/queued/*-linked.md
  orphan_seen game gm-2 96
  run cmd_reap
  assert_success
  grep -qF -- '- [/] linked' "$NOTES_FIXTURE/rows.game.agent" || fail "a linked row was un-started"
  grep -qF -- '- [/] the human is on it' "$NOTES_FIXTURE/rows.game.human" || fail "a human row was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

# NEGATIVE CONTROL: before ar-1260 the sweep read the agent lane only, so this human-sheet row, started by
# its item (run:) and left with none, sat in Next up for good (5 were un-started by hand on 2026-11-09).
@test "reap: a human-sheet row the fleet started is un-started once it stays orphaned DISPATCH_ORPHAN_ROW_HOURS (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-7 '- [/] fix y <!-- id:gm-7 run:1109 -->'
  run unstart_orphans
  assert_success
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "un-started on first sight"
  grep -qP '^bnb\tgame\tgm-7\t[0-9]+\thuman$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting not recorded: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # An agent-lane sighting of the same key is another row's: it does not age this one.
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-7 73
  run unstart_orphans
  refute_output --partial 'un-started'
  grep -qP '^bnb\tgame\tgm-7\t[0-9]+\thuman$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "human sighting lost"
  printf 'bnb\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 25 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: gm-7'
  grep -qF -- '- [ ] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
  grep -qxF 'notes --profile bnb ptask game unstart gm-7' "$NOTES_FIXTURE/calls.log" || fail "not un-started on the human sheet: $(cat "$NOTES_FIXTURE/calls.log")"
  assert_equal "$(jq -r 'select(.key == "gm-7") | .lane + " " + .verdict + ": " + .reason' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'human failed: started 24h with no queue item'
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "un-started row still tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

@test "reap: a human-sheet row with no run: is the human's even when an ended item named it, and a live item holds a run: row (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  # The human flipped it by hand after a cancelled run: no run:, so it is theirs.
  row game human gm-7 '- [/] fix y <!-- id:gm-7 -->'
  started_item gone lab:game-agent-7 '' '' 'board:game:gm-7'
  cp "$NOTES_FIXTURE/rows.game.human" "$SANDBOX/rows.kept"
  agent-queue move gone done --status cancelled >/dev/null
  mv "$SANDBOX/rows.kept" "$NOTES_FIXTURE/rows.game.human"
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'bnb\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "the human's own start was undone"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # A run: row a live item names keeps its start whatever its age.
  row game human gm-8 '- [/] fix z <!-- id:gm-8 run:1109 -->'
  started_item again lab:game-agent-8 '' '' 'board:game:gm-8' queued
  printf 'bnb\tgame\tgm-8\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.human" || fail "a linked row was un-started"
}

# NEGATIVE CONTROL for the column split: with tab as the separator, an empty marker took the brief's
# place, so this plan row lost its chain's hold.
@test "reap: an agent plan row with no marker keeps its brief, so its live chain holds it (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pp.md"
  row game agent 'plan pp' '- [/] plan pp: run its open phases'
  jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" \
    '{rows: [{profile: "bnb", project: "game", lane: "agent", id: null, text: "plan pp", state: "doing", raw: "- [/] plan pp: run its open phases", details: [$d]}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  started_item pp-p1 lab:game-agent-9 '' '' auto:plan-row queued
  sed -i "s|^mode: oneshot\$|mode: oneshot\nplan: $SANDBOX/pp.md|" "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game 'plan pp' 96
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "a plan row with a live chain was un-started"
}

@test "reap: a human-sheet row on a profile with automation off is never an orphan (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-7 '- [/] fix y <!-- id:gm-7 run:1109 -->'
  jq -cn --arg r '- [/] fix y <!-- id:gm-7 run:1109 -->' \
    '{rows: [{profile: "work", project: "game", lane: "human", id: "gm-7", state: "doing", automation: false, raw: $r}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'work\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "the human's tracker row was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

# NEGATIVE CONTROL: before ar-3262 no item named the plan row, so it was un-started past the grace
# while its chain still ran.
@test "reap: a started plan row keeps its start while an item of its plan's chain is active" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pp.md"
  row game agent gm-9 '- [/] plan pp: run its open phases <!-- id:gm-9 -->'
  jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" \
    '{rows: [{profile: "bnb", project: "game", lane: "agent", id: "gm-9", state: "doing", tags: [], details: [$d]}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  started_item pp-p1 lab:game-agent-9 '' '' auto:plan-row queued
  sed -i "s|^mode: oneshot\$|mode: oneshot\nplan: $SANDBOX/pp.md|" "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game gm-9 96
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "a plan row with a live chain was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # The chain gone and the row still started, it is an orphan like any other.
  rm "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game gm-9 96
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: gm-9'
}

@test "reap: a live item's started row keeps its start when the board's key for it is its text with tags (ar-206)" {
  # NEGATIVE CONTROL: rows() keyed by the list's text column (no id from the marker), the row read as an
  # orphan, was un-started past the grace with its session still up, as agent-29's was on 2026-10-28.
  project game beta "$SANDBOX/repos/game"
  # The real `ptask list` key is the row's text with its tags, not its id: rows() must read the id off the marker.
  row game agent 'fix(core): slots #tier/3 #size/m' '- [/] fix(core): slots #tier/3 #size/m #c1028 #low <!-- id:gm-4 run:1112 -->'
  started_item slots lab:game-agent-4 '' '' 'board:game:gm-4'
  sed -i 's/^lane: human$/lane: agent/' "$AGENT_QUEUE_DIR"/running/*-slots.md
  printf 'game-agent-4\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  # Both keys seen past the grace, so a reap that read the text key would un-start now, not just record it.
  orphan_seen game gm-4 96
  orphan_seen game 'fix(core): slots #tier/3 #size/m' 96
  run cmd_reap
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix(core): slots' "$NOTES_FIXTURE/rows.game.agent" || fail "a live item's tagged row was un-started"
  [ -n "$(qitem running slots)" ] || fail "the live item moved"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

@test "reap: a queue it cannot read un-starts no orphan" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-3 '- [/] fix y <!-- id:gm-3 -->'
  orphan_seen game gm-3 96
  stub agent-queue 'exit 1'
  run cmd_reap
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started blind"
  grep -q gm-3 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting lost"
}

@test "reap: a session several Claudes share says nothing about one item, so it never flips to waiting and a false waiting comes back" {
  started_item shared-1 hub:dotfiles
  started_item shared-2 hub:dotfiles '' '' human waiting
  started_item alone lab:game-agent-1
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.hub"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'printf "%s\n" "{\"target\":\"hub/dotfiles:1\",\"status\":\"waiting\"}" "{\"target\":\"hub/dotfiles:2\",\"status\":\"busy\"}" "{\"target\":\"lab/game-agent-1:1\",\"status\":\"waiting\"}" "{\"target\":\"lab/game-agent-1:2\",\"status\":\"shell\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem running shared-1)" ] || fail "a shared session flipped its item to waiting"
  [ -n "$(qitem running shared-2)" ] || fail "a false waiting on a shared session stayed"
  # Negative control: a shell window does not make a session shared, so its one Claude still counts.
  [ -n "$(qitem waiting alone)" ] || fail "a session with one Claude stopped reading as waiting"
}

@test "reap: a codex or opencode row beside a Claude is no second Claude, so the session is not shared (ar-4125)" {
  started_item alone lab:game-agent-1
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'printf "%s\n" "{\"target\":\"lab/game-agent-1:1\",\"harness\":\"claude\",\"status\":\"waiting\"}" "{\"target\":\"lab/game-agent-1:2\",\"harness\":\"codex\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem waiting alone)" ] || fail "a harness row beside the Claude made its session shared"
}

@test "reap: one reap at a time, so a reap beside a running one poses no cancelled ask again (ar-4798)" {
  settle_fixture
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  REAP_WAIT_S=0 run flock "$FLEET_DISPATCH_DIR/.reap" "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_success
  assert_output --partial 'so this one stood down'
  assert_output --regexp 'held by: [0-9]+ flock \(parent [0-9]+ '   # the holder is named (ar-8430)
  ! grep -qs '^agent-ask post ' "$NOTES_FIXTURE/calls.log" || fail "a reap beside a running one posed the ask"
  # NEGATIVE CONTROL: with no reap running, it reaps, and that reap poses the cancelled ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  refute_output --partial 'stood down'
  grep -qs '^agent-ask post ' "$NOTES_FIXTURE/calls.log" || fail "the unlocked reap posed no ask, so the lock proved nothing"
}

@test "reap settles a row whose #ask/ gate was answered another way: the human's skip drops it, any other answer or the judge's skip puts it on the decision sheet, a cancel asks again" {
  settle_fixture
  row game agent gm-1 "- [ ] feat(game): xbox p3 $T #ask/hold1/b <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): posthog counts $T #ask/skip1/a <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): judge answered $T #ask/judge1/a <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  row game agent gm-9 "- [ ] feat(game): joined ask $T #ask/gone2/a <!-- id:gm-9 -->"
  row game agent gm-10 "- [ ] feat(game): joined, no option $T #ask/gone2 <!-- id:gm-10 -->"
  row game agent gm-11 "- [ ] feat(game): joined a missing ask $T #ask/gone3/a <!-- id:gm-11 -->"
  row game agent gm-14 "- [ ] feat(game): duplicate ask $T #ask/gone4/a <!-- id:gm-14 -->"
  row game agent gm-12 "- [ ] feat(game): same cancelled ask $T #ask/gone1/b <!-- id:gm-12 -->"
  row game agent gm-13 "- [ ] feat(game): cancelled gate $T #ask/gate1/approve <!-- id:gm-13 -->"
  row game agent gm-5 "- [ ] feat(game): still waits $T #ask/hold1/a <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] feat(game): use the old key $T #ask/mint1/a <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] feat(game): approved launch $T #ask/appr1/a <!-- id:gm-7 -->"
  row game agent gm-15 "- [ ] check(deploy): live check $T #ask/slug1/a <!-- id:gm-15 -->"
  row game agent gm-16 "- [ ] feat(game): new board $T #ask/slug2/a <!-- id:gm-16 -->"
  row game human hm-1 "- [ ] feat(game): the human's own row $T #ask/skip1/a <!-- id:hm-1 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # on the board's one decision sheet (plan naur P4): the first such row posts it, the rest join it as lines, each
  # row gated on it with its dead gate off, recommended leave with the answer as its why; never unfiled or held
  grep -q '^- \[ \] feat(game): xbox p3 .*#ask/sheet1/line <!-- id:gm-1 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): use the old key .*#ask/sheet1/line <!-- id:gm-6 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): approved launch .*#ask/sheet1/line <!-- id:gm-7 -->' <<<"$rows"
  # a judge's skip is no drop (P15, ar-7844): the row stays open, on the sheet with the judge's answer as its why
  grep -q '^- \[ \] feat(game): judge answered .*#ask/sheet1/line <!-- id:gm-3 -->' <<<"$rows"
  run grep -E '#ask/(hold1/b|mint1/a|appr1/a|judge1/a) ' <<<"$rows"
  assert_failure
  grep -q 'context: Decision sheet terms: .* - gm-1 (leave): the human answered "a: keep it held until I say now" to ask hold1, and waited on another answer - gm-3 (leave): the judge answered "b: skip it" to ask judge1, and waited on another answer - .*gm-6 (leave): ' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  run grep -E 'unfile|^agent-hold set ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # NEGATIVE CONTROL: the human's skip still drops, with the answer as its why
  grep -q '^- \[x\] feat(game): posthog counts .*dropped: the human answered "b: skip it for now" to ask skip1, and #ask/skip1/a waited on another answer' <<<"$rows"
  # a pick stored as its slug is read by its option's meaning: one that opens with a skip drops, the meaning
  # in its why; one with a skip word further in ("do not drop it"), picked with a note, is held as typed.
  # NEGATIVE CONTROL: before ar-4665 gm-15 read "b", matched no skip, and was held (now: on the sheet).
  grep -q '^- \[x\] check(deploy): live check .*dropped: the human answered "b: skip the live check for now" to ask slug1' <<<"$rows"
  grep -q '^- \[ \] feat(game): new board .*#ask/sheet1/line <!-- id:gm-16 -->' <<<"$rows"
  grep -q ' - gm-16 (leave): the human answered "B (human: the new board first)" to ask slug2' "$HOME/.agent/asks/game/sheet1.md"
  ! grep -q 'gm-15' "$HOME/.agent/asks/game/sheet1.md" || fail "a skip pick went on the sheet, not dropped"
  # a cancelled ask (nobody decided) is posed again and the row gated on the new one, option kept; one
  # that joined another moves the gate to it. NEGATIVE CONTROL: before ar-4646 both rows were held.
  grep -q '^- \[ \] feat(game): cancelled ask .*#ask/rep1/a <!-- id:gm-4 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): joined ask .*#ask/hold1/a <!-- id:gm-9 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): joined, no option .*#ask/hold1 <!-- id:gm-10 -->' <<<"$rows"
  # expire's cancel as a duplicate of an answered ask is followed the same way (ar-4703)
  grep -q '^- \[ \] feat(game): duplicate ask .*#ask/hold1/a <!-- id:gm-14 -->' <<<"$rows"
  grep -q 'moved game row gm-14 from #ask/gone4/a to ask hold1: ask gone4 was cancelled as a duplicate of it' "$FLEET_DISPATCH_JOURNAL"
  # gone3 is itself a re-post: cancelled again, it is never posed a third time, and its row goes on the sheet, gate off.
  # NEGATIVE CONTROL: before ar-8874 gm-11 kept #ask/gone3/a, and starved named it every pass
  grep -q '^- \[ \] feat(game): joined a missing ask .*#ask/sheet1/line <!-- id:gm-11 -->' <<<"$rows" || fail "$rows"
  ! grep -q '#ask/gone3/a' <<<"$rows" || fail "$rows"
  grep -q ' - gm-11 (leave): ask gone3 was cancelled (joined nope99: the same question) and is not posed again' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  # one new ask per cancelled one, however many rows wait on it; a gate's default options keep a meaning
  grep -q '^- \[ \] feat(game): same cancelled ask .*#ask/rep1/b <!-- id:gm-12 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): cancelled gate .*#ask/rep2/approve <!-- id:gm-13 -->' <<<"$rows"
  # two re-posts and one decision sheet, an approval offering no drop
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 3
  run grep '^agent-ask post --kind approval ' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 1
  [[ $output == *'--options recs='* && $output != *'drop='* ]] || fail "sheet options: $output"
  grep -qF -- '--kind gate --project game --profile bnb --options approve=as\ the\ asker\ offered\ it\|hold=as\ the\ asker\ offered\ it' "$NOTES_FIXTURE/calls.log"
  grep -qF 'agent-ask post --kind question --project game --profile bnb --context Re-posed\ by\ fleet-dispatch:\ ask\ gone1\ was\ cancelled\ \(superseded\ by\ later\)' "$NOTES_FIXTURE/calls.log"
  grep -q 'posed cancelled ask gone1 again as rep1: game row gm-4 waits on it' "$FLEET_DISPATCH_JOURNAL"
  # before P15 the judge's skip dropped gm-3 (ar-7844)
  ! grep -q 'dropped game row gm-3' "$FLEET_DISPATCH_JOURNAL" || fail "the judge's skip dropped a row"
  grep -q 'put game row gm-3 on decision sheet sheet1: the judge answered "b: skip it" to ask judge1' "$FLEET_DISPATCH_JOURNAL"
  # a gate the answer releases and a human-sheet row are left alone
  grep -q '^- \[ \] feat(game): still waits .*#ask/hold1/a' <<<"$rows"
  cut -f2 "$NOTES_FIXTURE/rows.game.human" | grep -q '^- \[ \] feat(game): the human'
  grep -q 'put game row gm-1 on decision sheet sheet1: ' "$FLEET_DISPATCH_JOURNAL"
  grep -q 'dropped game row gm-2' "$FLEET_DISPATCH_JOURNAL"
  # settled once: the next reap finds no dead gate to act on
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  run grep -E 'agent-hold set|agent-ask post|ptask game --agent (drop|tag)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap: a re-post routed to a sheet row (or joining one) gates the row on that ask once, and an _unscoped ask is posed in the row's project (ar-5747, ar-8573)" {
  settle_fixture
  local d="$HOME/.agent/asks"
  printf 'id: act1\nstatus: cancelled\nproject: game\nkind: question\nquestion: Can you be at the panel with a keyboard?\nclosed_reason: stale\n' > "$d/game/act1.md"
  printf 'id: act2\nstatus: cancelled\nproject: game\nkind: question\nquestion: Can you be at the panel with a keyboard?\nclosed_reason: stale\n' > "$d/game/act2.md"
  # the ask the routed post filed its row under: the record names it, and the gate follows it once the ask is on file
  printf 'id: Rt1x\nstatus: cancelled\nproject: game\nkind: question\nquestion: Can you be at the panel with a keyboard?\nrouted_row: Rt1x\nclosed_reason: routed at post: an action, not a decision: sheet row sh-5\n' > "$d/game/Rt1x.md"
  mkdir -p "$d/_unscoped"
  printf 'id: loose1\nstatus: cancelled\nproject: _unscoped\nkind: question\noptions: queue|wait\noption_notes: queue it|wait\nquestion: Queue the measure?\nclosed_reason: stale\n' > "$d/_unscoped/loose1.md"
  # post as agent-ask's own: _unscoped is no canonical project, and an action is routed to a sheet row, exit 2, no id
  mv "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-ask-sheet"
  stub agent-ask "$(cat <<'STUB'
if [ "$1" = post ]; then
  [[ " $* " != *" --project _unscoped "* ]] || { echo "agent-ask post: '_unscoped' is not a canonical project (project-map.json)" >&2; exit 2; }
  if [[ $* == *"with a keyboard?"* ]]; then
    # the first post routes it (route_physical); a second of the same act joins that one (joined_reply)
    if ! grep -q '^agent-ask post routed' "$NOTES_FIXTURE/calls.log" 2>/dev/null; then
      printf 'agent-ask post %s\n' "routed" >> "$NOTES_FIXTURE/calls.log"
      echo "agent-ask post: no ask filed: this is an action for the human to do, not a decision. Filed sheet row (in the outbox for the game sheet). Ask Rt1x stands for it while the row is open; the human closing the row answers it done and runs its resume." >&2
    else
      printf 'agent-ask post %s\n' "joined" >> "$NOTES_FIXTURE/calls.log"
      echo "agent-ask post: no ask filed: this action is already on the game sheet for the human, so no second row was filed. Ask Rt1x stands for it while the row is open; the human closing the row answers it done and runs its resume." >&2
    fi
    exit 2
  fi
fi
exec agent-ask-sheet "$@"
STUB
)"
  row game agent gm-21 "- [ ] feat(game): keyboard test $T #ask/act1 <!-- id:gm-21 -->"
  row game agent gm-22 "- [ ] feat(game): keyboard test two $T #ask/act1 <!-- id:gm-22 -->"
  row game agent gm-23 "- [ ] feat(game): adopt the measure $T #ask/loose1/queue <!-- id:gm-23 -->"
  row game agent gm-24 "- [ ] feat(game): keyboard test three $T #ask/act2 <!-- id:gm-24 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # NEGATIVE CONTROL: before ar-5747 the routed post read as a failure, so both rows kept #ask/act1 and every pass posted again
  grep -q '^- \[ \] feat(game): keyboard test .*#ask/Rt1x <!-- id:gm-21 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] feat(game): keyboard test two .*#ask/Rt1x <!-- id:gm-22 -->' <<<"$rows"
  assert_equal "$(grep -c '^agent-ask post routed' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(cat "$REPOSED/act1")" Rt1x
  # a second ask for the same act joins the routed one, and its row waits on the same ask
  grep -q '^- \[ \] feat(game): keyboard test three .*#ask/Rt1x <!-- id:gm-24 -->' <<<"$rows" || fail "$rows"
  assert_equal "$(grep -c '^agent-ask post joined' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(cat "$REPOSED/act2")" Rt1x
  # NEGATIVE CONTROL: before ar-5747 loose1 was posted under _unscoped, refused, and gm-23 kept its dead gate
  grep -q '^- \[ \] feat(game): adopt the measure .*#ask/rep1/queue <!-- id:gm-23 -->' <<<"$rows" || fail "$rows"
  grep -qF 'agent-ask post --kind question --project game ' "$NOTES_FIXTURE/calls.log"
}

@test "reap: an ask cancelled in the human's words is not posed again; its row is dropped when they say to close it, else goes on the decision sheet" {
  settle_fixture
  local d="$HOME/.agent/asks/game"
  printf 'id: hum1\nstatus: cancelled\nproject: game\nkind: question\nquestion: Push the v1.14.0 tag?\nclosed_reason: human 2026-12-07: releases are not human rows\n' > "$d/hum1.md"
  printf 'id: hum3\nstatus: cancelled\nproject: game\nkind: question\nquestion: Is the gate needed?\nclosed_reason: human gate not needed, superseded\n' > "$d/hum3.md"
  printf 'id: hum2\nstatus: cancelled\nproject: game\nkind: question\nquestion: Wake the laptop?\nclosed_reason: the human: close it, same as ask hold1\n' > "$d/hum2.md"
  printf 'id: hum4\nstatus: cancelled\nproject: game\nkind: question\nquestion: Does a clone join?\nclosed_reason: human 2026-12-07: close device checks, raised again at next play\n' > "$d/hum4.md"
  printf 'id: live1\nstatus: pending\nproject: game\nkind: question\nquestion: Still open?\n' > "$d/live1.md"
  row game agent gm-31 "- [ ] feat(game): ship the tag $T #ask/hum1/a <!-- id:gm-31 -->"
  row game agent gm-32 "- [ ] feat(game): wake it $T #ask/hum2 <!-- id:gm-32 -->"
  row game agent gm-33 "- [ ] feat(game): superseded $T #ask/gone1 <!-- id:gm-33 -->"
  row game agent gm-34 "- [ ] feat(game): not the human $T #ask/hum3 <!-- id:gm-34 -->"
  row game agent gm-35 "- [ ] check(game): device check $T #ask/hum4/yes/no <!-- id:gm-35 -->"
  row game agent gm-36 "- [ ] check(game): two gates $T #ask/hum4 #ask/live1 <!-- id:gm-36 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # NEGATIVE CONTROL: before ar-8367 gm-35 stayed open on its dead gate and kept starved red (db-724, uK4PEW)
  grep -q '^- \[x\] check(game): device check .*dropped: ask hum4 was cancelled, and its gate ask/hum4/yes/no waited on it: human 2026-12-07: close device checks' <<<"$rows" || fail "$rows"
  # only the agents' cancels are posed again: gone1's "superseded" and hum3's "human gate ..." (no colon)
  [ -f "$NOTES_FIXTURE/calls.log" ] || fail "no calls.log"
  assert_equal "$(grep '^agent-ask post ' "$NOTES_FIXTURE/calls.log" | grep -vc -- '--kind approval ')" 2
  grep -qF 'ask\ hum3\ was\ cancelled' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  [ ! -e "$REPOSED/hum1" ] && [ ! -e "$REPOSED/hum2" ] && [ ! -e "$REPOSED/hum4" ] || fail "a human cancel was recorded as re-posted"
  # words that do not say to close the work, and an agent's "the human:", put the row on the decision sheet, its dead
  # gate off, recommended leave. NEGATIVE CONTROL: before ar-8874 both kept the dead gate, and starved named them
  grep -q '^- \[ \] feat(game): ship the tag .*#ask/sheet1/line <!-- id:gm-31 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] feat(game): wake it .*#ask/sheet1/line <!-- id:gm-32 -->' <<<"$rows" || fail "$rows"
  run grep -E '#ask/(hum1/a|hum2|hum4) ' <<<"$rows"
  assert_failure
  grep -q ' - gm-31 (leave): ask hum1 was cancelled in the human.s words, and ask/hum1/a waited on it: human 2026-12-07: releases are not human rows' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  # a second gate still pending is no close: the row goes on the sheet and keeps that gate
  grep -q '^- \[ \] check(game): two gates .*#ask/live1.*#ask/sheet1/line <!-- id:gm-36 -->' <<<"$rows" || fail "$rows"
  # an agent's cancel in the same pass (gone1, "superseded by later") is still posed again
  grep -q '^- \[ \] feat(game): superseded .*#ask/rep1 <!-- id:gm-33 -->' <<<"$rows" || fail "$rows"
}

@test "reap: an ask cancelled as moot or its premise gone is not posed again; the gate comes off and the row goes on (ar-10072)" {
  settle_fixture
  local d="$HOME/.agent/asks/game"
  printf 'id: moot1\nstatus: cancelled\nproject: game\nkind: question\nquestion: Drain the outbox?\nclosed_reason: moot: the outbox is empty, nothing to drain\n' > "$d/moot1.md"
  printf 'id: moot2\nstatus: cancelled\nproject: game\nkind: question\nquestion: Wait for the PR?\nclosed_reason: Premise gone: the PR merged\n' > "$d/moot2.md"
  row game agent gm-41 "- [ ] feat(game): drain it $T #ask/moot1/a <!-- id:gm-41 -->"
  row game agent gm-42 "- [ ] feat(game): after the PR $T #ask/moot2 #now <!-- id:gm-42 -->"
  # agent-hold release's cancel of a grant ask it could not answer (ar-10142: hSxXoj on ar-8625)
  printf 'id: moot3\nstatus: cancelled\nproject: game\nkind: approval\nquestion: Grant gm-44 on the landings hold?\noptions: grant|hold\nclosed_reason: moot: hold landings released, so there is no hold left to grant under\n' > "$d/moot3.md"
  row game agent gm-43 "- [ ] feat(game): superseded $T #ask/gone1 <!-- id:gm-43 -->"
  row game agent gm-44 "- [ ] feat(game): land under the hold $T #ask/moot3/grant <!-- id:gm-44 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # NEGATIVE CONTROL: before ar-10072 both were posed again (xFC9YE re-posed avKvrw's "moot: the outbox is empty")
  grep -q '^- \[ \] feat(game): drain it .* <!-- id:gm-41 -->' <<<"$rows" || fail "$rows"
  run grep -E '#ask/(moot1|moot2|moot3)|#ask/rep[0-9]+ <!-- id:gm-4[124]|#ask/sheet' <<<"$rows"
  assert_failure
  grep -q '^- \[ \] feat(game): after the PR .*#now <!-- id:gm-42 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] feat(game): land under the hold .* <!-- id:gm-44 -->' <<<"$rows" || fail "$rows"
  [ ! -e "$REPOSED/moot1" ] && [ ! -e "$REPOSED/moot2" ] && [ ! -e "$REPOSED/moot3" ] || fail "a moot cancel was posed again"
  grep -q 'took #ask/moot1/a off game row gm-41: ask moot1 was cancelled as moot (moot: the outbox is empty' "$FLEET_DISPATCH_JOURNAL"
  # an agent's other cancel in the same pass is still posed again
  grep -q '^- \[ \] feat(game): superseded .*#ask/rep1 <!-- id:gm-43 -->' <<<"$rows" || fail "$rows"
}

@test "reap: an ask routed to the human's sheet is never posed again; its row keeps its #ask gate whether the ask was routed to a hold or a sheet row and joins no hold, and a cancel after routing puts it on the decision sheet (ar-8410, ar-8574, ar-8874)" {
  settle_fixture
  local d="$HOME/.agent/asks/game"
  routed() { printf 'id: %s\nstatus: cancelled\nproject: game\nkind: question\nquestion: Plug in the drive?\nrouted_hold: %s\nclosed_reason: %s\n' "$@" > "$d/$1.md"; }
  routed rt1 human-Held 'routed at sweep: an action, not a decision: sheet row sh-1, hold human-Held'
  routed rt2 human-rt2 'routed at post: an action, not a decision: sheet row sh-2, hold human-rt2'
  routed rt3 human-rt3 'human 2026-12-08: close it, a duplicate of sh-1'
  printf 'routed_cancelled: 2026-12-08T20:00:00-0800\n' >> "$d/rt3.md"
  routed rt4 human-rt4 'dropped by the human'
  routed rt5 human-Held 'human 2026-12-08: close it, not needed now'
  printf 'routed_cancelled: 2026-12-08T20:00:00-0800\n' >> "$d/rt5.md"
  # routed to a sheet row (ar-8573): no hold to follow, the row stands for the act whatever agent-hold says
  printf 'id: rw1\nstatus: cancelled\nproject: game\nkind: question\nquestion: Plug in the drive?\nrouted_row: rw1\nclosed_reason: routed at post: an action, not a decision: sheet row sh-6\n' > "$d/rw1.md"
  printf 'id: rw2\nstatus: cancelled\nproject: game\nkind: question\nquestion: Plug in the drive?\nrouted_row: rw1\nclosed_reason: dropped by the human\nrouted_cancelled: 2026-12-09T20:00:00-0800\n' > "$d/rw2.md"
  # NEGATIVE CONTROL: before ar-8574 the standing hold (human-Held) retagged its row #hold/human-Held and the gone one (human-rt2) took its gate off; now both rows keep #ask
  # (agent-hold release answers the ask it was set under, which settles the gate), and no hold is read
  stub agent-hold 'echo "agent-hold $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  row game agent gm-41 "- [ ] feat(game): waits on a standing hold $T #ask/rt1 <!-- id:gm-41 -->"
  row game agent gm-42 "- [ ] feat(game): the human did it $T #ask/rt2/a <!-- id:gm-42 -->"
  row game agent gm-43 "- [ ] feat(game): cancelled, close it $T #ask/rt3 <!-- id:gm-43 -->"
  row game agent gm-44 "- [ ] feat(game): cancelled by the panel $T #ask/rt4 <!-- id:gm-44 -->"
  row game agent gm-45 "- [ ] feat(game): joined, then cancelled $T #ask/rt5 <!-- id:gm-45 -->"
  row game agent gm-46 "- [ ] feat(game): waits on a standing row $T #ask/rw1 <!-- id:gm-46 -->"
  row game agent gm-47 "- [ ] feat(game): joined a row, then cancelled $T #ask/rw2 <!-- id:gm-47 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # NEGATIVE CONTROL: before ar-8410 each was posed again, and a post after the hold was gone filed a new hold and sheet row
  run grep -c 'Plug.in.the.drive' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  for a in rt1 rt2 rt3 rt4 rt5 rw1 rw2; do [ ! -e "$REPOSED/$a" ] || fail "routed ask $a was recorded as re-posted"; done
  grep -q '^- \[ \] feat(game): waits on a standing hold .*#ask/rt1 <!-- id:gm-41 -->' <<<"$rows" || fail "$rows"
  ! grep -q '#hold/' <<<"$rows" || fail "$rows"
  ! grep -q '^agent-hold ' "$NOTES_FIXTURE/calls.log" || fail "a hold was read: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '^- \[ \] feat(game): the human did it .*#ask/rt2/a <!-- id:gm-42 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[x\] feat(game): cancelled, close it .*dropped: ask rt3 was cancelled' <<<"$rows" || fail "$rows"
  # a cancel after routing (the panel's drop) on the ask's own standing hold: the act is off, so the row goes on the
  # decision sheet, its dead gate off. NEGATIVE CONTROL: before ar-8874 it kept #ask/rt4, and starved named it every pass
  grep -q '^- \[ \] feat(game): cancelled by the panel .*#ask/sheet1/line <!-- id:gm-44 -->' <<<"$rows" || fail "$rows"
  grep -q ' - gm-44 (leave): ask rt4 was cancelled after it was routed to the human.s sheet (dropped by the human), so no close of its row answers ask/rt4' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  # a cancel of an ask that joined another's standing hold: the human's close words drop the row, it never follows that hold
  grep -q '^- \[x\] feat(game): joined, then cancelled .*dropped: ask rt5 was cancelled' <<<"$rows" || fail "$rows"
  # a row-routed ask keeps its gate until the human closes the sheet row (that answers it); a cancel after routing puts
  # the row on the decision sheet
  grep -q '^- \[ \] feat(game): waits on a standing row .*#ask/rw1 <!-- id:gm-46 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] feat(game): joined a row, then cancelled .*#ask/sheet1/line <!-- id:gm-47 -->' <<<"$rows" || fail "$rows"
  run grep -E '#ask/(rt4|rw2) ' <<<"$rows"
  assert_failure
  # settled once: the next reap posts, drops and moves nothing
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  run grep -E 'agent-ask post|ptask game --agent (drop|tag)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap: a row an earlier pass put on #hold/human-<id> goes back to #ask/<id>, once; a hold naming no ask on file, and any other hold, stay (ar-8574)" {
  settle_fixture
  local d="$HOME/.agent/asks/game"
  printf 'id: rt1\nstatus: cancelled\nproject: game\nkind: question\nquestion: Plug in the drive?\nrouted_hold: human-rt1\nclosed_reason: routed at post: an action, not a decision: sheet row sh-1, hold human-rt1\n' > "$d/rt1.md"
  row game agent gm-51 "- [ ] feat(game): on the hold agent-ask set $T #hold/human-rt1 <!-- id:gm-51 -->"
  row game agent gm-52 "- [ ] feat(game): on a hold of no ask $T #hold/human-nope <!-- id:gm-52 -->"
  row game agent gm-53 "- [ ] feat(game): on a resource hold $T #hold/release-cut <!-- id:gm-53 -->"
  # an ask of that id that never set the hold (pending, no routed_hold) leaves a hand-set human-<id> hold alone
  printf 'id: pend1\nstatus: pending\nproject: game\nkind: question\nquestion: q?\n' > "$d/pend1.md"
  row game agent gm-54 "- [ ] feat(game): on a hand-set hold $T #hold/human-pend1 <!-- id:gm-54 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  grep -q '^- \[ \] feat(game): on the hold agent-ask set .*#ask/rt1 <!-- id:gm-51 -->' <<<"$rows" || fail "$rows"
  ! grep -q 'on the hold agent-ask set .*#hold/' <<<"$rows" || fail "$rows"
  grep -q '#hold/human-nope <!-- id:gm-52 -->' <<<"$rows" || fail "$rows"
  grep -q '#hold/release-cut <!-- id:gm-53 -->' <<<"$rows" || fail "$rows"
  grep -q '#hold/human-pend1 <!-- id:gm-54 -->' <<<"$rows" || fail "$rows"
  grep -q 'moved game row gm-51 from #hold/human-rt1 back to #ask/rt1' "$FLEET_DISPATCH_JOURNAL" || fail "$(cat "$FLEET_DISPATCH_JOURNAL")"
  # once: the next pass retags nothing
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  run grep -E 'ptask game --agent tag' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap settles an answered decision sheet line by line: start, sheet, leave, a row's own word, and the rest on the next sheet (plan naur P4)" {
  settle_fixture
  local d="$HOME/.agent/asks/game" k
  printf '%s\n' 'id: sheet9' 'status: answered' 'kind: approval' 'answered_by: human' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
    'context: Decision sheet terms: pick one. Lines: - gm-1 (start): its last 2 runs failed - gm-2 (sheet, capability: physical): a device run - gm-3 (leave): held - gm-4 (sheet): a call - gm-5 (start): flaky - gm-6 (leave): stale' \
    'options: recs|start-all|sheet-all|leave-all' 'answer: gm-4 leave, gm-6 drop, rest recs' > "$d/sheet9.md"
  printf '%s\n' 'id: sheet8' 'status: cancelled' 'kind: approval' 'closed_reason: stale' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
    'context: Decision sheet terms: pick one. Lines: - gm-8 (start): flaky' 'options: recs|start-all|sheet-all|leave-all' > "$d/sheet8.md"
  printf '%s\n' 'id: sheet7' 'status: cancelled' 'kind: approval' 'closed_reason: human 2026-12-10: drop these' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
    'context: Decision sheet terms: pick one. Lines: - gm-9 (leave): held' 'options: recs|start-all|sheet-all|leave-all' > "$d/sheet7.md"
  for k in 1 2 3 4 5 6 7; do row game agent "gm-$k" "- [ ] fix(game): row $k $T #ask/sheet9/line <!-- id:gm-$k -->"; done
  row game agent gm-8 "- [ ] fix(game): row 8 $T #ask/sheet8/line <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] fix(game): row 9 $T #ask/sheet7/line <!-- id:gm-9 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # start: gated on the sheet itself, which its answer clears, so picks start the row as gated work
  grep -q '^- \[ \] fix(game): row 1 .*#ask/sheet9 <!-- id:gm-1 -->' <<<"$rows"
  grep -q '^- \[ \] fix(game): row 5 .*#ask/sheet9 <!-- id:gm-5 -->' <<<"$rows"
  # sheet: the row moves to the human lane with the capability its line names, its gate and #worker/ tag off
  grep -qxF 'notes --profile bnb ptask game lane human --detail capability: physical gm-2' "$NOTES_FIXTURE/calls.log" || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  grep -q '^- \[ \] fix(game): row 2 #tier/1 <!-- id:gm-2 -->' <<<"$(cut -f2 "$NOTES_FIXTURE/rows.game.human")"
  # leave, by the line's recommendation (gm-3) or the row's own word over it (gm-4): no sheet asks about it again
  grep -q '^- \[ \] fix(game): row 3 .*#ask/sheet9/left <!-- id:gm-3 -->' <<<"$rows"
  grep -q '^- \[ \] fix(game): row 4 .*#ask/sheet9/left <!-- id:gm-4 -->' <<<"$rows"
  # drop only by the human's word for that row
  grep -q '^- \[x\] fix(game): row 6 .*dropped: the human answered "gm-4 leave, gm-6 drop, rest recs" on decision sheet sheet9' <<<"$rows"
  # a row the answer does not decide (no line) and each row of a cancelled sheet go on the next sheet, rec kept
  grep -q '#ask/sheet1/line <!-- id:gm-7 -->' <<<"$rows"
  grep -q '#ask/sheet1/line <!-- id:gm-8 -->' <<<"$rows"
  grep -q ' - gm-7 (leave): .* - gm-8 (start): sheet sheet8 was cancelled (stale)' "$d/sheet1.md" || fail "$(cat "$d/sheet1.md")"
  # a sheet cancelled in the human's words names no row, so it drops none: its rows join the next sheet too.
  # NEGATIVE CONTROL: before ar-8874 gm-9 kept #ask/sheet7/line, dead, and starved named it every pass
  grep -q '#ask/sheet1/line <!-- id:gm-9 -->' <<<"$rows" || fail "$rows"
  grep -q ' - gm-9 (leave): sheet sheet7 was cancelled (human 2026-12-10: drop these)' "$d/sheet1.md" || fail "$(cat "$d/sheet1.md")"
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  # NEGATIVE CONTROL: the answer says drop, yet SETTLE_SKIP_RE reads no sheet whole: only gm-6 is dropped
  run grep -c '^- \[x\]' <<<"$rows"
  assert_output 1
  # the start gate clears and the leave gate stays dead (row-state still reads a leave row live: fleet_dispatch_row_state.bats)
  run agent-queue gate --json --all
  assert_equal "$(jq -r 'select(.tag == "ask/sheet9") | .state' <<<"$output" | sort -u)" clear
  assert_equal "$(jq -r 'select(.tag == "ask/sheet9/left") | .state' <<<"$output" | sort -u)" dead
  # settled once: a second reap moves nothing and posts nothing
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  run grep -E 'agent-ask (post|line)|ptask game (--agent )?(drop|tag|lane)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap settles a project line of the decision sheet for each of its rows: inbox unfiles, start retags, recs takes the line's recommendation, a row's own word wins, and an undecided line goes back to route (plan mighty-dawn P14, show-me-all-347-keen-karp P6)" {
  settle_fixture
  local d="$HOME/.agent/asks/game" k
  # sheet_doc <id> <answer> <lines> -- an answered decision sheet
  sheet_doc() {
    printf '%s\n' "id: $1" 'status: answered' 'kind: approval' 'answered_by: human' \
      'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
      "context: Decision sheet terms: pick one. Lines: $3" 'options: recs|start-all|sheet-all|leave-all' "answer: $2" > "$d/$1.md"
  }
  sheet_doc sheet7 'game inbox, gp-2 leave, gm-1 inbox, rest recs' \
    '- game (project, leave): rows gp-1 gp-2: no lab stage - gm-1 (leave): held'
  sheet_doc sheet6 'game start' '- game (project, inbox): rows gq-1: no lab stage'
  sheet_doc sheet4 'recs' '- game (project, leave): rows gq-2: no lab stage'
  sheet_doc sheet3 'game drop' '- game (project, leave): rows gq-3: no lab stage'
  # a line posted before project lines carried a recommendation: recs has nothing to take
  sheet_doc sheet5 'recs' '- game (project, start or inbox, no recommendation): rows gq-5: no lab stage'
  # a started project row (bare gate) on a sheet since cancelled: no line of its own, so it goes back to route
  printf '%s\n' 'id: sheet2' 'status: cancelled' 'kind: approval' 'closed_reason: stale' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
    'context: Decision sheet terms: pick one. Lines: - game (project, leave): rows gq-4: no lab stage' \
    'options: recs|start-all|sheet-all|leave-all' > "$d/sheet2.md"
  row game agent gq-4 "- [ ] fix(game): started then cancelled $T #ask/sheet2 <!-- id:gq-4 -->"
  for k in 1 2; do row game agent "gp-$k" "- [ ] fix(game): project row $k $T #ask/sheet7/project <!-- id:gp-$k -->"; done
  row game agent gm-1 "- [ ] fix(game): its own line $T #ask/sheet7/line <!-- id:gm-1 -->"
  row game agent gq-1 "- [ ] fix(game): started project $T #ask/sheet6/project <!-- id:gq-1 -->"
  row game agent gq-2 "- [ ] fix(game): recs only $T #ask/sheet4/project <!-- id:gq-2 -->"
  row game agent gq-3 "- [ ] fix(game): project drop $T #ask/sheet3/project <!-- id:gq-3 -->"
  row game agent gq-5 "- [ ] fix(game): recs on an old line $T #ask/sheet5/project <!-- id:gq-5 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # inbox: the row leaves the agent board for the project Inbox, and its drop says how to take it back
  grep -q '(was gp-1)' "$NOTES_FIXTURE/inbox.game" || fail "$(cat "$NOTES_FIXTURE/inbox.game" 2>&1)"
  grep -q '^- \[x\] fix(game): project row 1 .*reopen gp-1 to take it back' <<<"$rows" || fail "$rows"
  # its answered gate came off first, so "reopen gp-1" brings back a row the next reap does not unfile again
  run grep -c 'sheet7/project' "$NOTES_FIXTURE/inbox.game"
  assert_output 0
  run grep -E 'sheet7/project <!-- id:gp-1 ' <<<"$rows"
  assert_failure
  # the row's own word over its project's: gp-2 stays, left
  grep -q '^- \[ \] fix(game): project row 2 .*#ask/sheet7/left <!-- id:gp-2 -->' <<<"$rows"
  # start: gated on the sheet itself, which its answer clears
  grep -q '^- \[ \] fix(game): started project .*#ask/sheet6 <!-- id:gq-1 -->' <<<"$rows"
  # recs takes the project line's recommendation: leave, so gq-2 stays, left, as a leave leaves it
  grep -q '^- \[ \] fix(game): recs only .*#ask/sheet4/left <!-- id:gq-2 -->' <<<"$rows" || fail "$rows"
  # NEGATIVE CONTROL: recs on a line with no recommendation, and a project-wide drop (no option), decide nothing: the
  # gate comes off, and the next route puts the row on its project's line again; neither row is dropped
  grep -q '^- \[ \] fix(game): recs on an old line #worker/fleet #tier/1 <!-- id:gq-5 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] fix(game): project drop #worker/fleet #tier/1 <!-- id:gq-3 -->' <<<"$rows" || fail "$rows"
  grep -q '^- \[ \] fix(game): started then cancelled #worker/fleet #tier/1 <!-- id:gq-4 -->' <<<"$rows" || fail "$rows"
  # NEGATIVE CONTROL: inbox is a project line's word alone, so gm-1's own line goes on the next sheet, rec kept, never unfiled
  run grep -c '(was gm-1)' "$NOTES_FIXTURE/inbox.game"
  assert_output 0
  grep -q '#ask/sheet1/line <!-- id:gm-1 -->' <<<"$rows" || fail "$rows"
  grep -q ' - gm-1 (leave): ' "$d/sheet1.md"
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  run grep -c '^- \[x\]' <<<"$rows"
  assert_output 1
}

@test "reap: a project line's inbox that notes refuses (a started row) takes the gate off, so route reads the row again, never a dead gate each pass (plan mighty-dawn P14)" {
  settle_fixture
  printf '%s\n' 'id: sheet7' 'status: answered' 'kind: approval' 'answered_by: human' \
    'question: Decision sheet: start, move to your sheet, or leave each game agent row below?' \
    'context: Decision sheet terms: pick one. Lines: - game (project, leave): rows gp-1: no lab stage' \
    'options: recs|start-all|sheet-all|leave-all' 'answer: game inbox' > "$HOME/.agent/asks/game/sheet7.md"
  row game agent gp-1 "- [ ] fix(game): project row $T #ask/sheet7/project <!-- id:gp-1 -->"
  touch "$NOTES_FIXTURE/unfile.fail"
  run settle_answered_gates
  assert_success
  grep -q '^- \[ \] fix(game): project row #worker/fleet #tier/1 <!-- id:gp-1 -->' <(cut -f2 "$NOTES_FIXTURE/rows.game.agent") ||
    fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  # NEGATIVE CONTROL: notes taking the unfile moves the row to the Inbox
  rm "$NOTES_FIXTURE/unfile.fail"
  row game agent gp-2 "- [ ] fix(game): project row 2 $T #ask/sheet7/project <!-- id:gp-2 -->"
  run settle_answered_gates
  grep -q '(was gp-2)' "$NOTES_FIXTURE/inbox.game"
}

@test "sheet_pick: a row's own word, then the one bulk option; recs reads the line, and two bulk options decide nothing" {
  local ctx='Lines: - gm-1 (start): a - gm-2 (sheet, capability: physical): b - gm-12 (leave): c'
  run sheet_pick gm-1 'recs' "$ctx";                   assert_output start
  run sheet_pick gm-2 'rest recs' "$ctx";              assert_output sheet
  run sheet_pick gm-1 'gm-1: leave, rest recs' "$ctx"; assert_output leave
  run sheet_pick gm-1 'gm-1:leave, rest start-all' "$ctx"; assert_output leave   # no space after the colon
  run sheet_pick gm-1 'GM-1 drop' "$ctx";              assert_output drop
  run sheet_pick gm-1 'gm-12 drop, rest start-all' "$ctx"; assert_output start   # gm-12's word is not gm-1's
  run sheet_pick gm-12 'sheet-all' "$ctx";             assert_output sheet
  run sheet_pick gm-1 'recs but gm-2 sheet-all' "$ctx"; assert_output ''       # two bulk options: no pick
  run sheet_pick gm-1 'drop them all' "$ctx";          assert_output ''        # drop is no bulk option
  run sheet_pick gm-9 'recs' "$ctx";                   assert_output ''        # recs with no line
  # a project line: the row's word, then the project's (never drop), then a bulk option; recs needs the project's line
  run sheet_pick gp-1 'game inbox' "$ctx" game;        assert_output inbox
  run sheet_pick gp-1 'gp-1 leave, game inbox' "$ctx" game; assert_output leave
  run sheet_pick gp-1 'gp-1 drop' "$ctx" game;         assert_output drop
  run sheet_pick gp-1 'game drop, rest recs' "$ctx" game; assert_output ''
  run sheet_pick gp-1 'start-all' "$ctx" game;         assert_output start
  run sheet_pick gp-1 'gamex inbox' "$ctx" game;       assert_output ''        # another project's word
  local pctx='Lines: - game (project, inbox): rows gp-1: no lab stage - gamex (project, leave): rows gx-1: no lab stage - gm-1 (start): a'
  run sheet_pick gp-1 'recs' "$pctx" game;             assert_output inbox     # the project line's recommendation
  run sheet_pick gx-1 'rest recs' "$pctx" gamex;       assert_output leave
  run sheet_pick gx-1 'recs' 'Lines: - gamex (project, start): rows gx-1: a' gamex; assert_output ''  # NEGATIVE CONTROL: recs never answers start
  run sheet_pick gp-1 'gp-1 leave, rest recs' "$pctx" game; assert_output leave
  run sheet_pick gp-1 'recs' "$pctx" ame;              assert_output ''        # NEGATIVE CONTROL: no line of its own
}

@test "reap moves an #after/ gate on a row sent to the human sheet to the sheet row, in either lane and across projects and profiles, and leaves every other gate (ar-3172, ar-4768)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): the base $T <!-- id:gm-1 -->"
  row game human hm-1 "- [ ] feat(game): a copy of an open row (agent row gm-1) <!-- id:hm-1 -->"
  row game agent gm-2 "- [ ] feat(game): waits on an open row $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-5 "- [x] feat(game): pin bump $T <!-- id:gm-5 dropped: on the game sheet: dispatch skipped it (waits) -->"
  row game human hm-5 "- [ ] feat(game): pin bump (agent row gm-5) <!-- id:hm-5 -->"
  row game agent gm-4 "- [ ] feat(game): play tests $T #after/gm-5 <!-- id:gm-4 -->"
  row game human hm-7 "- [ ] feat(game): rolled augments (agent row gm-7) <!-- id:hm-7 -->"
  row game human hm-8 "- [ ] feat(game): augments in the bag #after/gm-7 (agent row gm-8) <!-- id:hm-8 -->"
  row game agent gm-3 "- [ ] feat(game): waits on a row nobody filed $T #after/gm-404 <!-- id:gm-3 -->"
  # a gate on another project's row follows it to that project's sheet (apo-181 on ucp-2631, ar-4768)
  row app human ap-9 "- [ ] feat(app): store upload (agent row ap-8) <!-- id:ap-9 -->"
  row game agent gm-10 "- [ ] feat(game): waits on app's ap-8 $T #after/ap-8 <!-- id:gm-10 -->"
  # and across profiles: the copy sits on the dropped row's profile, the gated row keeps its own (ar-1298 on ucp-1443, ar-3172)
  echo personal > "$NOTES_FIXTURE/profile.tools"
  row game human hm-14 "- [ ] feat(game): per-game tags (agent row gm-13) <!-- id:hm-14 -->"
  row tools agent tl-1 "- [ ] feat(tools): backfill versions $T #after/gm-13 <!-- id:tl-1 -->"
  # a copy the human already closed is not where the work went
  row game human hm-11 "- [x] feat(game): closed copy (agent row gm-11) <!-- id:hm-11 -->"
  row game agent gm-12 "- [ ] feat(game): waits on gm-11 $T #after/gm-11 <!-- id:gm-12 -->"
  run follow_moved_gates
  assert_success
  local agent human; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent") human=$(cut -f2 "$NOTES_FIXTURE/rows.game.human")
  # dropped onto the sheet (agent lane), and gone from the board with its copy there (human lane)
  grep -q '^- \[ \] feat(game): play tests .*#after/hm-5 <!-- id:gm-4 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): augments in the bag (agent row gm-8) #after/hm-7 <!-- id:hm-8 -->' <<<"$human"
  [[ $agent != *'#after/gm-5'* && $human != *'#after/gm-7'* ]]
  # an open gate stays though a copy names it; a dead one with no copy is route's (row_state's move ungate)
  grep -q '^- \[ \] feat(game): waits on an open row .*#after/gm-1 <!-- id:gm-2 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on a row nobody filed .*#after/gm-404 <!-- id:gm-3 -->' <<<"$agent"
  # NEGATIVE CONTROL: before ar-4768 the copy had to sit on the gated row's own project, so this stayed #after/ap-8
  grep -q '^- \[ \] feat(game): waits on app.s ap-8 .*#after/ap-9 <!-- id:gm-10 -->' <<<"$agent"
  [[ $agent != *'#after/ap-8'* ]]
  grep -q '^- \[ \] feat(game): waits on gm-11 .*#after/gm-11 <!-- id:gm-12 -->' <<<"$agent"
  # NEGATIVE CONTROL: before this the copy had to sit on the gated row's own profile, so tl-1 stayed #after/gm-13
  grep -q '^- \[ \] feat(tools): backfill versions .*#after/hm-14 <!-- id:tl-1 -->' <<<"$(cut -f2 "$NOTES_FIXTURE/rows.tools.agent")"
  grep -qxF 'notes --profile personal ptask tools --agent tag --remove after/gm-13 --add after/hm-14 tl-1' "$NOTES_FIXTURE/calls.log"
  kpi_bar 99; run row_state_write; assert_success
  run cmd_route --dry-run
  assert_line --regexp $'^ungate\tgame\tgm-3\t#after/gm-404 waits on a row dropped or never filed: '
  run cmd_starved
  refute_output --partial 'gm-3 ('
  refute_output --partial 'gm-4 ('
  refute_output --partial 'hm-8 ('
  refute_output --partial 'tl-1 ('
}

@test "reap follows a dead #after/ gate to the copy its drop names, by id, though the copy is aimed past the open release (ar-4825)" {
  project game beta "$SANDBOX/repos/game"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  row game agent gm-20 "- [x] feat(game): pin bump $T <!-- id:gm-20 dropped: on the game sheet as hm-20: dispatch skipped it (waits) -->"
  row game human hm-20 "- [ ] feat(game): pin bump #v2.0.0 (agent row gm-20) <!-- id:hm-20 -->"
  row game agent gm-21 "- [ ] feat(game): play tests $T #after/gm-20 <!-- id:gm-21 -->"
  # a copy the drop names that the human closed is not where the work went, and no text search overrides it
  row game agent gm-24 "- [x] feat(game): shaders $T <!-- id:gm-24 dropped: on the game sheet as hm-24: dispatch skipped it (stage) -->"
  row game human hm-24 "- [x] feat(game): shaders (agent row gm-24) <!-- id:hm-24 -->"
  row game human hm-25 "- [ ] feat(game): shaders again (agent row gm-24) <!-- id:hm-25 -->"
  row game agent gm-25 "- [ ] feat(game): waits on shaders $T #after/gm-24 <!-- id:gm-25 -->"
  # NEGATIVE CONTROL: a drop that names no copy is found only by the open board's text, which lists no v2.0.0 row
  row game agent gm-22 "- [x] feat(game): old drop $T <!-- id:gm-22 dropped: on the game sheet: dispatch skipped it (waits) -->"
  row game human hm-22 "- [ ] feat(game): old drop #v2.0.0 (agent row gm-22) <!-- id:hm-22 -->"
  row game agent gm-23 "- [ ] feat(game): waits on the old drop $T #after/gm-22 <!-- id:gm-23 -->"
  # NEGATIVE CONTROL: a failed --id read moves no gate that pass, not even by the text search
  echo 'board locked' > "$NOTES_FIXTURE/board.id.fail"
  run follow_moved_gates
  assert_success
  run grep -c '#after/hm-' "$NOTES_FIXTURE/rows.game.agent"
  assert_output 0
  rm "$NOTES_FIXTURE/board.id.fail"
  run follow_moved_gates
  assert_success
  local agent; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  grep -q '^- \[ \] feat(game): play tests .*#after/hm-20 <!-- id:gm-21 -->' <<<"$agent"
  grep -q 'moved game row gm-21 from #after/gm-20 to #after/hm-20: row gm-20 went there' "$FLEET_DISPATCH_JOURNAL"
  grep -q '^- \[ \] feat(game): waits on shaders .*#after/gm-24 <!-- id:gm-25 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on the old drop .*#after/gm-22 <!-- id:gm-23 -->' <<<"$agent"
}

@test "reap follows a dead #after/ gate to every open row a 'moved:' drop names, and leaves one moved to a file (ar-5747)" {
  project game beta "$SANDBOX/repos/game"
  # a human row split into agent rows (the 2026-11-30 playground review): one open, one in progress, one closed
  row game human hm-30 "- [x] feat(game): netcode marks <!-- id:hm-30 carried:2 dropped: moved: agent rows gm-31, gm-32, gm-33 -->"
  row game agent gm-31 "- [ ] feat(game): registry stores lag marks $T <!-- id:gm-31 -->"
  row game agent gm-32 "- [/] feat(game): matches page shows them $T <!-- id:gm-32 -->"
  row game agent gm-33 "- [x] feat(game): marks schema $T <!-- id:gm-33 -->"
  row game agent gm-34 "- [ ] feat(game): session pull $T #after/hm-30 <!-- id:gm-34 -->"
  # moved to a file, no row: nowhere to follow, so reap leaves it for route, whose ungate takes it off (ar-7842)
  row game human hm-35 "- [x] feat(game): ingest a clip <!-- id:hm-35 dropped: moved: improvements.md -->"
  row game agent gm-36 "- [ ] feat(game): pin bump for the clip $T #after/hm-35 <!-- id:gm-36 -->"
  # NEGATIVE CONTROL: a drop that names only the gated row itself, or only closed rows, moves nothing
  row game human hm-37 "- [x] feat(game): folded <!-- id:hm-37 dropped: moved: agent rows gm-38 -->"
  row game agent gm-38 "- [ ] feat(game): waits on its own move $T #after/hm-37 <!-- id:gm-38 -->"
  row game human hm-39 "- [x] feat(game): finished elsewhere <!-- id:hm-39 dropped: moved: agent rows gm-33 -->"
  row game agent gm-40 "- [ ] feat(game): waits on closed work $T #after/hm-39 <!-- id:gm-40 -->"
  # NEGATIVE CONTROL: split siblings that kept the dead gate never wait on each other; an outside row still follows both
  row game human hm-41 "- [x] feat(game): siblings <!-- id:hm-41 dropped: moved: agent rows gm-42 and gm-43 -->"
  row game agent gm-42 "- [ ] feat(game): first half $T #after/hm-41 <!-- id:gm-42 -->"
  row game agent gm-43 "- [ ] feat(game): second half $T #after/hm-41 <!-- id:gm-43 -->"
  row game agent gm-44 "- [ ] feat(game): after both halves $T #after/hm-41 <!-- id:gm-44 -->"
  # NEGATIVE CONTROL: an id in the drop's free text is not where the work went
  row game human hm-45 "- [x] feat(game): parked <!-- id:hm-45 dropped: moved: improvements.md (superseded by gm-31) -->"
  row game agent gm-46 "- [ ] feat(game): waits on parked $T #after/hm-45 <!-- id:gm-46 -->"
  run follow_moved_gates
  assert_success
  local agent; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  grep -q '^- \[ \] feat(game): session pull .*#after/gm-31 #after/gm-32 <!-- id:gm-34 -->' <<<"$agent"
  [[ $agent != *'#after/hm-30'* && $agent != *'#after/gm-33'* ]]
  grep -qxF 'notes --profile bnb ptask game --agent tag --remove after/hm-30 --add after/gm-31 --add after/gm-32 gm-34' "$NOTES_FIXTURE/calls.log"
  grep -q 'moved game row gm-34 from #after/hm-30 to #after/gm-31 #after/gm-32: row hm-30 went there' "$FLEET_DISPATCH_JOURNAL"
  grep -q '^- \[ \] feat(game): pin bump for the clip .*#after/hm-35 <!-- id:gm-36 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on its own move .*#after/hm-37 <!-- id:gm-38 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on closed work .*#after/hm-39 <!-- id:gm-40 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): first half .*#after/hm-41 <!-- id:gm-42 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): second half .*#after/hm-41 <!-- id:gm-43 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): after both halves .*#after/gm-42 #after/gm-43 <!-- id:gm-44 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on parked .*#after/hm-45 <!-- id:gm-46 -->' <<<"$agent"
  kpi_bar 99; run row_state_write; assert_success
  run cmd_starved
  refute_output --partial 'gm-34 ('
  refute_output --partial 'gm-36 ('
  run cmd_route --dry-run
  assert_line --regexp $'^ungate\tgame\tgm-36\t#after/hm-35 waits on a row dropped or never filed: '
  refute_output --partial 'gm-34'
}

@test "reap follows a dead #after/ gate through each dup close to the copy the dropped row's drop names (ar-5747)" {
  project game beta "$SANDBOX/repos/game"
  # gm-50 was folded into gm-51, folded into gm-52, which dispatch dropped to the sheet as hm-52 (apo-181 on ucp-4157, 2026-12-04)
  row game human gm-50 "- [x] feat(game): store upload (agent row gm-49) <!-- id:gm-50 dup:gm-51 -->"
  row game agent gm-51 "- [x] feat(game): store upload again $T <!-- id:gm-51 dup:gm-52 -->"
  row game agent gm-52 "- [x] feat(game): store upload, final $T <!-- id:gm-52 dropped: on the game sheet as hm-52: dispatch skipped it (too-big) -->"
  row game human hm-52 "- [ ] feat(game): store upload, final (agent row gm-52) <!-- id:hm-52 -->"
  row game agent gm-53 "- [ ] feat(game): store page $T #after/gm-50 <!-- id:gm-53 -->"
  # NEGATIVE CONTROL: a dup cycle that never reaches a drop moves nothing and still ends
  row game agent gm-60 "- [x] feat(game): loop a $T <!-- id:gm-60 dup:gm-61 -->"
  row game agent gm-61 "- [x] feat(game): loop b $T <!-- id:gm-61 dup:gm-60 -->"
  row game agent gm-62 "- [ ] feat(game): waits on the loop $T #after/gm-60 <!-- id:gm-62 -->"
  # NEGATIVE CONTROL: folded into a row that was dropped with no copy: nowhere to follow
  row game agent gm-70 "- [x] feat(game): folded away $T <!-- id:gm-70 dup:gm-71 -->"
  row game agent gm-71 "- [x] feat(game): dropped for good $T <!-- id:gm-71 dropped: moved: improvements.md -->"
  row game agent gm-72 "- [ ] feat(game): waits on the fold $T #after/gm-70 <!-- id:gm-72 -->"
  # a row with its own sheet copy is followed there first, though it was also folded into a drop with no copy
  row game agent gm-80 "- [x] feat(game): tagged builds $T <!-- id:gm-80 dup:gm-71 -->"
  row game human hm-80 "- [ ] feat(game): tagged builds (agent row gm-80) <!-- id:hm-80 -->"
  row game agent gm-81 "- [ ] feat(game): waits on tagged builds $T #after/gm-80 <!-- id:gm-81 -->"
  # each control's gate reads dead, so the move code runs on it
  run agent-queue gate after/gm-50 after/gm-60 after/gm-70 after/gm-80
  assert_equal "$(grep -c '^dead ' <<<"$output")" 4
  run follow_moved_gates
  assert_success
  local agent; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # NEGATIVE CONTROL: before ar-5747 the copy was read from gm-50's own marker, which names none, so this stayed #after/gm-50
  grep -q '^- \[ \] feat(game): store page .*#after/hm-52 <!-- id:gm-53 -->' <<<"$agent"
  grep -q 'moved game row gm-53 from #after/gm-50 to #after/hm-52: row gm-50 (folded into gm-52) went there' "$FLEET_DISPATCH_JOURNAL"
  grep -q '^- \[ \] feat(game): waits on the loop .*#after/gm-60 <!-- id:gm-62 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on the fold .*#after/gm-70 <!-- id:gm-72 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on tagged builds .*#after/hm-80 <!-- id:gm-81 -->' <<<"$agent"
  grep -q 'moved game row gm-81 from #after/gm-80 to #after/hm-80: row gm-80 went there' "$FLEET_DISPATCH_JOURNAL"
}

@test "reap settle: a cancelled ask on a row whose done item's PR merged closes the row on merge proof, with no hold and no new ask" {
  landed_item MERGED
  settle_fixture
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_answered_gates
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  run grep -E '^agent-(hold set|ask post) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap settle: a cancelled ask whose done item's PR closed unmerged is asked again, and one whose forge does not answer waits" {
  # NEGATIVE CONTROL: a done item is not done work until its PR merged; the row is not closed.
  landed_item CLOSED
  settle_fixture
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a <!-- id:fix-crash -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  agent-queue list --json --state done --since 3650d | jq -e 'select(.slug == "fix-crash")' >/dev/null
  # the board row id is fix-crash here, so point the item at it
  f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done"); sed -i 's/^from: .*/from: board:game:fix-crash/' "$f"
  : > "$NOTES_FIXTURE/pr.state"   # the forge does not answer: nothing changes this pass
  run settle_answered_gates
  assert_success
  run grep -E '^agent-(hold set|ask post) |--agent (done|tag)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.state"
  run settle_answered_gates
  assert_success
  grep -q '^fix crash.- \[ \] fix crash #ask/rep1/a <!-- id:fix-crash -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep -E '^agent-hold set |--agent done' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap settle: a cancelled ask closes the row from the item that landed, though a later run reused its slug (ar-4678)" {
  # NEGATIVE CONTROL: before ar-4678 the slug read the rerun, which has no PR, and the ask was posed again (rep1).
  landed_item MERGED
  settle_fixture
  rerun_item failed
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_answered_gates
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  run grep -E '^agent-(hold set|ask post) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # merged: went on the record that landed, never on the rerun the slug reads
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.merged // ""')" ''
}

@test "reap: an ended item leaves a row a newer item works: no un-start and no failure counted twice (ar-4678)" {
  # 2026-11-21: one failed item un-started ar-4041 under its rerun three times, and asked about it after "2 failures".
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status failed >/dev/null
  run settle_row fix-crash
  assert_output --partial 'un-started game: fix crash (queue item fix-crash ended failed, stopped)'   # control: its own row
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
  printf 'fix crash\t- [/] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"   # the rerun started it again
  started_item fix-crash-2 lab:game-agent-2 run '' 'board:game:fix crash'
  agent-queue set fix-crash-2 lane=agent >/dev/null
  run settle_row fix-crash
  assert_success
  assert_output ''
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started the row a newer item works"
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
}

# ended_on_row <slug> <finished> <status> [field: value]... -- a second ended item on pr_item's row, written into done/
# with its end fields: a cancel through agent-queue closes the item's session, whose helper the sandbox lacks.
ended_on_row() {
  local slug=$1 fin=$2 st=$3 f; shift 3
  started_item "$slug" lab:game-agent-2 run '' 'board:game:fix crash' done/2026-11-03
  f="$AGENT_QUEUE_DIR/done/2026-11-03/20261103-100000-$slug.md"
  sed -i "s/^lane: human/lane: agent/; /^---$/i status: $st\nfinished: $fin" "$f"
  local kv; for kv in "$@"; do sed -i "/^---$/i $kv" "$f"; done
}

@test "reap rows reads each board once and settles only the done items whose row is started (ar-8430)" {
  # 2026-12-08: a settle_row for every done item, each a queue read and a whole-board read, took reap rows from
  # 5 s to 101 s as 146 done items piled up, and timed passes ran past their 15 min timer.
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$FLEET_DISPATCH_DIR"
  local k d f; d=$(date +%F)
  for k in a b c d e f; do
    case $k in a | b) row game agent "fix $k" "- [/] fix $k" ;; *) row game agent "fix $k" "- [ ] fix $k" ;; esac
    started_item "fix-$k" lab:game-agent-1 run '' "board:game:fix $k" "done/$d"
    f="$AGENT_QUEUE_DIR/done/$d/20261103-100000-fix-$k.md"
    sed -i "s/^lane: human/lane: agent/; /^---$/i status: failed\nfinished: ${d}T10:00:00Z" "$f"
  done
  : > "$NOTES_FIXTURE/calls.log"
  run reap_done_rows
  assert_success
  assert_output --partial 'un-started game: fix a (queue item fix-a ended failed)'
  assert_output --partial 'un-started game: fix b (queue item fix-b ended failed)'
  assert_equal "$(grep -c 'un-started' <<<"$output")" 2
  # NEGATIVE CONTROL: the one read of the board, then settle_row's own for each started row; one settle_row per
  # done item read it six times.
  assert_equal "$(grep -c 'ptask game --agent list' "$NOTES_FIXTURE/calls.log")" 3
  grep -qF -- '- [ ] fix a' "$NOTES_FIXTURE/rows.game.agent" || fail "fix a not un-started"
}

@test "reap: an older returned item leaves the row to a newer one cancelled as done, which drops it (ar-7930)" {
  # 2026-12-07: the returned item settled first and un-started ar-7930, so its rerun's cancel --as done never dropped it.
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status cancelled >/dev/null
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -i 's/^finished: .*/finished: 2026-11-03T11:00:00Z/; 0,/^status: /s//end_reason: returned\n&/' "$f"
  ended_on_row fix-crash-2 2026-11-03T12:00:00Z cancelled 'cancel_why: already fixed by #12' 'cancel_as: done'
  run settle_row fix-crash
  assert_success
  assert_output ''
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "the older item un-started the row"
  run settle_row fix-crash-2
  assert_success
  assert_output --partial 'dropped game: fix crash (queue item fix-crash-2 cancelled: already fixed by #12)'
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row un-started"
  ! grep -qs '"verdict":"failed"' "$VERDICTS" || fail "a returned item or a cancel as done was recorded failed"
}

@test "reap: an older failed item still un-starts and counts when the newer item on its row only returned (ar-7930 control)" {
  # NEGATIVE CONTROL: only a newer cancel that drops the row takes it over; a newer return records no failure of its own,
  # so the older failure would be lost if the older item deferred to it.
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status failed >/dev/null
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -i 's/^finished: .*/finished: 2026-11-03T11:00:00Z/' "$f"
  ended_on_row fix-crash-2 2026-11-03T12:00:00Z cancelled 'cancel_why: parked on a gate' 'end_reason: returned'
  run settle_row fix-crash
  assert_success
  assert_output --partial 'un-started game: fix crash (queue item fix-crash ended failed, stopped)'
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
}

@test "reap: an item that ended returned with its row gated records no failure; one with no gate on its row still does (ar-5955)" {
  # NEGATIVE CONTROL: before ar-5955 each return counted as a failed run; two asked "start again after 2 runs failed?" and every
  # answered retry started another session on the same blocked row. A return that left no gate would refill at once, so it counts.
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status cancelled >/dev/null
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -i '0,/^status: /s//end_reason: returned\n&/' "$f"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .end_reason)" returned
  printf 'fix crash\t- [/] fix crash #at/2099-01-01/0900\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_row fix-crash
  assert_success
  assert_output --partial 'un-started game: fix crash (queue item fix-crash ended cancelled, returned)'
  ! grep -qs '"verdict":"failed"' "$VERDICTS" || fail "a returned item with a gated row was recorded failed"
  printf 'fix crash\t- [/] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_row fix-crash
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
}

@test "reap settle: a row the sheet will not gate keeps its dead gate, and the next reap puts it on the sheet" {
  settle_fixture
  row game agent gm-1 "- [ ] feat(game): held by a person $T #ask/hold1/b <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): fresh key $T #ask/mint1/a <!-- id:gm-2 -->"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  stub notes '[[ " $* " == *" tag "* ]] && exit 1; exec notes-real "$@"'
  run settle_answered_gates
  assert_success
  assert_output --partial 'game row gm-1 did not join its board'"'"'s decision sheet (the human answered'
  assert_output --partial 'game row gm-2 did not join its board'"'"'s decision sheet (the human answered'
  # both rows keep their gate; each new sheet no row took is cancelled, never left open with no line gated on it
  grep -q $'\t- \\[ \\] .*#ask/hold1/b <!-- id:gm-1 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q $'\t- \\[ \\] .*#ask/mint1/a <!-- id:gm-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '^agent-ask cancel sheet1 ' "$NOTES_FIXTURE/calls.log"
  grep -q '^agent-ask cancel sheet2 ' "$NOTES_FIXTURE/calls.log"
  mv "$SANDBOX/bin/notes-real" "$SANDBOX/bin/notes"
  run settle_answered_gates
  assert_success
  grep -q '#ask/sheet3/line <!-- id:gm-1 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#ask/sheet3/line <!-- id:gm-2 -->' "$NOTES_FIXTURE/rows.game.agent"
  ! grep -q '^agent-hold ' "$NOTES_FIXTURE/calls.log" || fail "settle set a hold"
}

@test "reap settle: a re-post whose retag failed is kept, and the next pass gates the row on it instead of asking again" {
  settle_fixture
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.real"
  stub notes '[[ " $* " == *" --agent tag "* ]] && exit 1; exec notes.real "$@"'
  run settle_answered_gates
  assert_success
  assert_output --partial 'could not retag game row gm-4 from #ask/gone1/a to #ask/rep1'
  run grep -E '^agent-ask cancel ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  mv "$SANDBOX/bin/notes.real" "$SANDBOX/bin/notes"
  run settle_answered_gates
  assert_success
  grep -q '#ask/rep1/a <!-- id:gm-4 -->' "$NOTES_FIXTURE/rows.game.agent"
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
}

# shaping_item <slug> <row id> <state> [tags] -- an agent-lane item promoted from game row <row id>, tagged shaping unless <tags> says otherwise.
shaping_item() {
  started_item "$1" lab:game-agent-5 '' '' "board:game:$2" "$3"
  sed -i -e 's/^lane: human$/lane: agent/' -e "/^from: /a tags: ${4-shaping}" "$AGENT_QUEUE_DIR/$3"/*-"$1".md
}

@test "reap: a queued shaping item whose row closed by a split is cancelled as moot; an open row's, a started one and a plain item stay (ar-10153)" {
  # NEGATIVE CONTROL: before ar-10153 nothing read a queued item's row once it closed, so shape-split stayed
  # queued, as ar-8625's did on 2026-12-17 after a plan session split its row into ar-10136 and ar-10137.
  project game beta "$SANDBOX/repos/game"
  row game agent gm-3 '- [x] shape me <!-- id:gm-3 dropped: split -> gm-4, gm-5 -->'
  row game agent gm-6 '- [/] shape me too <!-- id:gm-6 -->'
  shaping_item shape-split gm-3 queued
  shaping_item shape-open gm-6 queued
  shaping_item shape-live gm-3 running
  shaping_item plain-split gm-3 queued fix
  printf 'game-agent-5\n' > "$NOTES_FIXTURE/tmux.sessions.lab"   # the running item's session is up, so reap leaves it
  run cmd_reap
  assert_success
  assert_output --partial 'cancelled shaping item shape-split (row gm-3 closed: dropped: split -> gm-4, gm-5)'
  assert_equal "$(agent-queue show shape-split --json | jq -r '[.state, .status, .cancel_as, .cancel_why] | join("|")')" \
    'done|cancelled|moot|row gm-3 closed before its shaping started (dropped: split -> gm-4, gm-5)'
  assert_equal "$(agent-queue show shape-open --json | jq -r .state)" queued
  assert_equal "$(agent-queue show shape-live --json | jq -r .state)" running
  assert_equal "$(agent-queue show plain-split --json | jq -r .state)" queued
  grep -qF -- '- [/] shape me too' "$NOTES_FIXTURE/rows.game.agent" || fail "the open row was touched"
}

@test "reap: a shaping item whose row the id read cannot return, or whose read fails, stays queued (ar-10153)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-3 '- [x] shape me <!-- id:gm-3 dropped: split -> gm-4 -->'
  shaping_item shape-gone gm-9 queued
  run cancel_shaped_away
  assert_success
  assert_output ''
  shaping_item shape-split gm-3 queued
  echo 'notes: board locked' > "$NOTES_FIXTURE/board.id.fail"
  run cancel_shaped_away
  assert_success
  assert_output ''
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | sort | xargs)" 'shape-gone shape-split'
}
