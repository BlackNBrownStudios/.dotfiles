#!/usr/bin/env bats
# agent-queue sessions: --running records, mine, claim, start at add, a tmux session and an account on an item.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.

load 'common'

@test "add --title writes one title line; an item without one has no title key" {
  "$AQ" add --project game --slug t --title $'Fix the  thing\nnow' "the long task text"
  [ "$(field "$(item queued t)" title)" = "Fix the thing now" ]
  "$AQ" add --project game --slug u "no title given"
  ! grep -q '^title:' "$(item queued u)"
}

@test "plan mode and --running are recorded; --running starts in running/" {
  "$AQ" add --project game --mode plan --slug p "plan this"
  [ "$(field "$(item queued p)" mode)" = plan ]
  run "$AQ" add --project game --running --session dotfiles-70 --slug by-hand "this session"
  assert_success
  f="$(item running by-hand)"
  [ "$(field "$f" session)" = lab:dotfiles-70 ]
  [ -n "$(field "$f" started)" ]
}

# 2026-11-18: 18 live items had no origin, every one a session's own --running record, and
# fleet-dispatch counted each as one of its runs.
@test "a --running record writes no origin, so it has no by, and each other item's by is its origin through the items engine's origin map" {
  "$AQ" add --project game --running --session dotfiles-71 --slug mine "this session"
  [ -z "$(field "$(item running mine)" origin)" ]
  local o
  for o in run resume hand scratch ask sweep; do
    "$AQ" add --project game --running --slug "o-$o" "started by $o" >/dev/null
    "$AQ" set "o-$o" "origin=$o" >/dev/null
  done
  "$AQ" add --project game --slug waits "not started" >/dev/null
  run "$AQ" list --json --state active
  assert_success
  assert_equal "$(jq -sSc 'map({(.slug): .by}) | add' <<<"$output")" \
    '{"mine":null,"o-ask":"ask","o-hand":"hand","o-resume":"resume","o-run":"dispatch","o-scratch":"hand","o-sweep":"sweep","waits":null}'
}

# 2026-11-20: about 800 of a week's 1715 from: human items were sessions' own --running records, so
# `human` did not mean the human asked (ar-4154).
@test "add --running is from session in a Claude session, item:<slug> in a queue item's, over fleet-host-run too, human only at a terminal or with --want; an ask: item files no story row" {
  story_notes
  CLAUDE_CODE_SESSION_ID=s1 "$AQ" add --project level --running --slug hand-own "chore(x): its own work" >/dev/null
  [ "$(field "$(item running hand-own)" from)" = session ]
  CLAUDE_CODE_SESSION_ID=s2 AGENT_QUEUE_ITEM=hand-own "$AQ" add --project level --running --slug sub "chore(x): a part of it" >/dev/null
  [ "$(field "$(item running sub)" from)" = item:hand-own ]
  CLAUDE_CODE_SESSION_ID=s3 "$AQ" add --project level --running --want human --slug asked "feat(x): the human's want" >/dev/null
  [ "$(field "$(item running asked)" from)" = human ]
  CLAUDE_CODE_SESSION_ID=s4 "$AQ" add --project level --running --from shepherd --slug named "chore(x): named" >/dev/null
  [ "$(field "$(item running named)" from)" = shepherd ]
  "$AQ" add --project level --running --slug typed "chore(x): typed at a terminal" >/dev/null
  [ "$(field "$(item running typed)" from)" = human ]
  # negative control: a queued add from a session keeps its old default; only --running changed.
  CLAUDE_CODE_SESSION_ID=s5 "$AQ" add --project level --priority low --slug later "chore(x): later" >/dev/null
  [ "$(field "$(item queued later)" from)" = human ]
  # The ask is an ask: item's record, so no story row is filed for it; a session's record files one.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --running --from ask:AbC1 --slug ask-resume-abc1 "/captain game go" >/dev/null
  [ "$(field "$(item running ask-resume-abc1)" from)" = ask:AbC1 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -n "$(field "$(item running hand-own)" row)" ]
  run "$AQ" add --project level --from ask: --slug bad "x"
  assert_failure; assert_output --partial "--from is human, session,"
  # Through fleet-host-run (ar-11257): the worker finds no claude above sshd, only the forwarded ids.
  export FLEET_HOST=workstation FLEET_HOSTS_JSON='{"name":"hp-victus","dest":"u@hp","port":22}'
  # the worker: sshd drops the caller's env, and agent-panel there finds no claude above the call, so its kind is the human's
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  export AGENT_CALLER_FAKE='{"kind":"human"}'
  CLAUDE_CODE_SESSION_ID=s1 AGENT_QUEUE_ITEM=its-item fleet-host-run hp-victus "$AQ" add --project level --running --slug remote-item "chore(x): run on a worker" >/dev/null
  [ "$(field "$(item running remote-item)" from)" = item:its-item ]
  CLAUDE_CODE_SESSION_ID=s1 fleet-host-run hp-victus "$AQ" add --project level --running --slug remote-session "chore(x): a session on a worker" >/dev/null
  [ "$(field "$(item running remote-session)" from)" = session ]
  # negative control: with no id to forward it is the human's, as a terminal on the worker is
  fleet-host-run hp-victus "$AQ" add --project level --running --slug remote-typed "chore(x): typed on a worker" >/dev/null
  [ "$(field "$(item running remote-typed)" from)" = human ]
}

@test "--running records <server>:<session> on any world; only a worktree session (<repo>-agent-N) records; a checkout session, declared or not, or no tmux, records none" {
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0" run "$AQ" add --project game --running --slug here "this session"
  assert_success
  [ "$(field "$(item running here)" session)" = lab:dotfiles-agent-9 ]
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.session"
  TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" run "$AQ" add --project game --running --slug hubbed "from a hub window"
  assert_success
  [ -z "$(field "$(item running hubbed)" session)" ]
  printf 'dotfiles-agent-3\n' > "$NOTES_FIXTURE/tmux.session"
  TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" run "$AQ" add --project game --running --slug hubwt "from a hub worktree session"
  assert_success
  [ "$(field "$(item running hubwt)" session)" = hub:dotfiles-agent-3 ]
  printf 'tools\n' > "$NOTES_FIXTURE/tmux.session"
  TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" run "$AQ" add --project game --running --slug hubtools "from an undeclared checkout session"
  assert_success
  [ -z "$(field "$(item running hubtools)" session)" ]
  TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" run "$AQ" add --project game --running --session given --slug given "given"
  [ "$(field "$(item running given)" session)" = lab:given ]
  run "$AQ" add --project game --running --slug nowhere "no tmux"
  [ -z "$(field "$(item running nowhere)" session)" ]
}

# 2026-11-23: ar-2000-prom-zsh and ar-2000-probe-missing failed while their session was live on razer-laptop (ar-5957).
@test "--running records host: on a fleet worker, with or without a worktree session, the lease holder too; a machine off the roster or a session given by name records none" {
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  export FLEET_HOST=razer-laptop TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0"
  export FLEET_HOSTS_JSON='{"name":"razer-laptop","dest":"u@razer","port":22}'
  run "$AQ" add --project game --running --slug worker "on a worker"
  assert_success
  [ "$(field "$(item running worker)" session)" = lab:dotfiles-agent-9 ]
  [ "$(field "$(item running worker)" host)" = razer-laptop ]
  # (the fleet-lease stub says this machine holds the lease: no lease is asked, since the lease moves, and a run its
  # holder started with no host: read as the next holder's own; 2026-12-08: the workstation failed razer-laptop's
  # live plesa-wlak-me-through-expressive-p16)
  # negative controls: a machine the roster does not list records none (reap reads an unlisted host as gone),
  # and neither does a session given by name
  FLEET_HOSTS_JSON='{"name":"other-laptop","dest":"u@o","port":22}' run "$AQ" add --project game --running --slug unlisted "not in the roster"
  [ -z "$(field "$(item running unlisted)" host)" ]
  run "$AQ" add --project game --running --session given --slug given "given"
  [ -z "$(field "$(item running given)" host)" ]
  # a hand session in a hub window or a main checkout records no tmux session, so host: is all that tells the
  # holder's reap where its Claude runs (2026-12-07: razer-laptop settled four live workstation sessions, ar-4935 P3)
  printf 'tools\n' > "$NOTES_FIXTURE/tmux.session"
  run "$AQ" add --project game --running --slug nosess "a checkout session"
  [ -z "$(field "$(item running nosess)" session)" ]
  [ "$(field "$(item running nosess)" host)" = razer-laptop ]
}

@test "a bare session is refused when no world declares @agents, and cancel kills nothing on a value with no server" {
  rm "$HOME/.config/tmux-servers/lab.conf"
  run "$AQ" add --project game --running --session given --slug given "given"
  assert_failure
  assert_output --partial 'no world declares @agents'
  sandbox_worlds
  "$AQ" add --project game --running --session lab:x --slug bare "bare"
  sed -i 's/^session: .*/session: dotfiles/' "$(item running bare)"
  run "$AQ" drop bare
  assert_success
  assert_not_called 'kill-session'
}

@test "mine: the active item this tmux session records; none exits 1, two exit 2" {
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0"
  run "$AQ" mine
  assert_failure 1
  "$AQ" add --project game --running --slug here "this session"
  "$AQ" add --project game --running --session lab:other --slug elsewhere "another session"
  run "$AQ" mine
  assert_success
  assert_output here
  run "$AQ" mine --session lab:other
  assert_output elsewhere
  "$AQ" add --project game --running --slug second "a second task here"
  run "$AQ" mine
  assert_failure 2
  "$AQ" move here done --status ok
  "$AQ" move second done --status ok
  run "$AQ" mine
  assert_failure 1
}

@test "mine: a review item of the same tmux session is not this one's; only a running one is" {
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0"
  "$AQ" add --project game --running --session lab:dotfiles --slug earlier "an earlier conversation"
  "$AQ" move earlier review
  run "$AQ" mine
  assert_failure 1
}

@test "mine: the Claude session decides first, across tmux sessions and in review; none with a session id exits 1" {
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0"
  "$AQ" add --project game --running --session lab:dotfiles --slug tmux-only "an item of the same tmux session"
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --running --slug ours "this conversation's item"
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" mine
  assert_success
  assert_output ours
  "$AQ" move ours review
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" mine
  assert_output ours
  unset TMUX
  CLAUDE_CODE_SESSION_ID=sid-none run "$AQ" mine
  assert_failure 1
}

@test "mine --sid: that Claude session's item only, never the tmux session's; two exit 2" {
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0"
  "$AQ" add --project game --running --session lab:dotfiles --slug tmux-only "an item of the same tmux session"
  run "$AQ" mine --sid sid-none
  assert_failure 1
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --running --slug ours "this conversation's item"
  CLAUDE_CODE_SESSION_ID=sid-other run "$AQ" mine --sid sid-a
  assert_success
  assert_output ours
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --running --slug second "another"
  run "$AQ" mine --sid sid-a
  assert_failure 2
}

@test "add --running records the Claude session, a queued add does not; the row grammar's type and area; claim adds a session once" {
  printf '%s\t%s\t%s\t%s\t1\n' "fix(agent-land): mine picks a waiting item" fix agent-land "mine picks a waiting item" \
    "feat(queue): a ledger" feat queue "a ledger" > "$NOTES_FIXTURE/row.parse"
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --running --slug typed "fix(agent-land): mine picks a waiting item"
  f="$(item running typed)"
  [ "$(field "$f" sessions)" = sid-a ]
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --priority high --slug later "queued for another session"
  [ -z "$(field "$(item queued later)" sessions)" ]
  [ "$(field "$f" type)" = fix ]
  [ "$(field "$f" area)" = agent-land ]
  "$AQ" add --project game --slug untyped "Menu: pick sides"
  assert_called 'notes row parse'
  [ -z "$(field "$(item queued untyped)" sessions)" ]
  [ -z "$(field "$(item queued untyped)" type)" ]
  "$AQ" add --project game --slug titled --title "feat(queue): a ledger" "the long brief"
  [ "$(field "$(item queued titled)" area)" = queue ]
  run "$AQ" claim typed --sid sid-b
  assert_success
  CLAUDE_CODE_SESSION_ID=sid-b run "$AQ" claim typed
  assert_output --partial "already claimed"
  [ "$(field "$f" sessions)" = "sid-a sid-b" ]
  run "$AQ" claim typed --sid 'x;rm'
  assert_failure
  run "$AQ" claim typed
  assert_failure
  assert_output --partial "no Claude session"
  "$AQ" move typed done --status ok
  # sessions is the history of who worked the item, so a done item takes a later session (agent-land's second-repo PR).
  run "$AQ" claim typed --sid sid-c
  assert_success
  [ "$("$AQ" show typed --json | jq -r .sessions)" = "sid-a sid-b sid-c" ]
  run "$AQ" claim nosuch --sid sid-c
  assert_failure
  assert_output --partial "no item: nosuch"
}

@test "a session's own claim of a queued item takes it: running, with its tmux session; a --sid claim leaves it queued (ar-1693)" {
  "$AQ" add --project game --slug phase "a plan phase queued for later"
  "$AQ" claim phase --sid sid-d >/dev/null
  [ -n "$(item queued phase)" ] || fail "a starter's --sid claim moved the item"
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0" CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" claim phase
  assert_success
  assert_output --partial 'phase: queued -> running'
  f="$(item running phase)"
  [ "$(field "$f" session)" = lab:dotfiles-agent-9 ]
  [ "$(field "$f" sessions)" = "sid-d sid-a" ]
  [ -n "$(field "$f" started)" ]
  # a claim of a running item adds the session and moves nothing
  CLAUDE_CODE_SESSION_ID=sid-b run "$AQ" claim phase
  assert_success
  refute_output --partial -- '->'
  [ "$(field "$(item running phase)" sessions)" = "sid-d sid-a sid-b" ]
  # a session already on a queued item (a --sid claim, a run before a requeue) takes it all the same
  "$AQ" add --project game --slug again "requeued after a run"
  "$AQ" claim again --sid sid-e >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-e run "$AQ" claim again
  assert_output --partial 'already claimed'
  assert_output --partial 'again: queued -> running'
  [ "$(field "$(item running again)" sessions)" = sid-e ]
}

@test "add --running warns when an active item of the project holds its area; a queued add, another project or another area does not" {
  printf '%s\t%s\t%s\t%s\t1\n' "fix(menu): the back button" fix menu "the back button" \
    "feat(Menu): a settings page" feat Menu "a settings page" "fix(save): slots" fix save "slots" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --running --session lab:peer --slug first "fix(menu): the back button"
  run "$AQ" add --project game --running --slug second "feat(Menu): a settings page"
  assert_success
  assert_output --partial 'area Menu on game is already held by first (running in lab:peer)'
  [ -n "$(item running second)" ] || fail "a hand start was refused"
  run "$AQ" add --project game --running --slug other-area "fix(save): slots"
  refute_output --partial 'already held'
  run "$AQ" add --project app --running --slug other-project "fix(menu): the back button"
  refute_output --partial 'already held'
  run "$AQ" add --project game --slug later "fix(menu): the back button"
  refute_output --partial 'already held'
  # a queued item that turns running (a session's own claim, start --item) is told too, never of itself
  run env CLAUDE_CODE_SESSION_ID=sid-h "$AQ" claim later
  assert_output --partial 'area menu on game is already held by first (running in lab:peer)'
  refute_output --partial 'held by later'
  [ -n "$(item running later)" ] || fail "a claim on a held area was refused"
}

# A session a refused claim recorded reads as the item's live one, and dispatch would never start it (ar-11125).
@test "a session's own claim of a held item is refused and leaves no session on it" {
  "$AQ" add --project game --slug base "fix(menu): the back button"
  "$AQ" add --project game --slug waits --after base "fix(save): slots"
  CLAUDE_CODE_SESSION_ID=sid-r run "$AQ" claim waits
  assert_failure
  assert_output --partial 'after base'
  run cat "$(item queued waits)"
  assert_success
  refute_output --partial 'sid-r'
}

@test "a session's own claim records host: on any fleet worker, the lease holder too (ar-5957)" {
  "$AQ" add --project game --slug onworker "queued for a worker"
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  export FLEET_HOSTS_JSON='{"name":"razer-laptop","dest":"u@razer","port":22}
{"name":"workstation","dest":"u@ws","port":22}'
  FLEET_HOST=razer-laptop TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0" CLAUDE_CODE_SESSION_ID=sid-w run "$AQ" claim onworker
  assert_success
  [ "$(field "$(item running onworker)" host)" = razer-laptop ]
  # a claim from a hub window, with no worktree session, records host: too (ar-4935 P3)
  "$AQ" add --project game --slug inhub "queued for a hub session"
  printf 'tools\n' > "$NOTES_FIXTURE/tmux.session"
  FLEET_HOST=razer-laptop TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" CLAUDE_CODE_SESSION_ID=sid-hub run "$AQ" claim inhub
  assert_success
  [ "$(field "$(item running inhub)" host)" = razer-laptop ]
  # its work resumed on the holder by a second own claim: host: follows, so reap reads that machine's Claude
  FLEET_HOST=workstation TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" CLAUDE_CODE_SESSION_ID=sid-hub2 run "$AQ" claim inhub
  assert_success
  [ "$(field "$(item running inhub)" host)" = workstation ]
  # a running item with a tmux session keeps the host: that names where that session lives
  FLEET_HOST=workstation TMUX="$SANDBOX/tmp/tmux-1000/hub,123,0" CLAUDE_CODE_SESSION_ID=sid-w2 run "$AQ" claim onworker
  assert_success
  [ "$(field "$(item running onworker)" host)" = razer-laptop ]
  printf 'dotfiles-agent-9\n' > "$NOTES_FIXTURE/tmux.session"
  "$AQ" add --project game --slug onholder "queued for the holder"
  # the holder records itself: the lease moves, and an item with no host: reads as whichever machine holds it next
  FLEET_HOST=workstation TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0" CLAUDE_CODE_SESSION_ID=sid-h run "$AQ" claim onholder
  assert_success
  [ "$(field "$(item running onholder)" host)" = workstation ]
  # a stale host: from an earlier run does not outlive the claim that rewrites session:
  "$AQ" add --project game --slug stale "queued with an old host"
  "$AQ" set stale host=old-worker
  FLEET_HOST=off-roster TMUX="$SANDBOX/tmp/tmux-1000/lab,123,0" CLAUDE_CODE_SESSION_ID=sid-s run "$AQ" claim stale
  assert_success
  [ -z "$(field "$(item running stale)" host)" ]
}

# ar-5957 review: with host: on a worker's hand item, its own cancel must still spare its own session (ar-4902, ar-5293).
@test "cancel from a worker hand item's own session leaves that session up even though host: names this machine" {
  printf 'dotfiles-agent-4\n' > "$NOTES_FIXTURE/tmux.session"
  export FLEET_HOST=razer-laptop FLEET_HOSTS_JSON='{"name":"razer-laptop","dest":"u@razer","port":22}'
  export AGENT_CALLER_FAKE='{"kind":"human","claude":true,"item":"mine","origin":"hand"}'
  TMUX="$SANDBOX/tmp/tmux-1000/lab,1,0" FLEET_LEASE_STUB_RC=1 AGENT_QUEUE_ITEM=mine run "$AQ" add --project game --running --slug mine "mine"
  assert_success
  "$AQ" set mine origin=hand
  [ "$(field "$(item running mine)" host)" = razer-laptop ]
  TMUX="$SANDBOX/tmp/tmux-1000/lab,1,0" AGENT_QUEUE_ITEM=mine run "$AQ" drop mine --why "done another way"
  assert_success
  assert_output --partial "left lab:dotfiles-agent-4 open: it is the caller's own session"
}

# ar-12873: dispatch reuses session names, and returning an item in review whose run had long ended killed
# lab:dotfiles-agent-13, by then another item's run (2026-12-31).
@test "return closes a session only when no later-started item records the same host and server:session" {
  stub_bin tmux-close-here 'echo "here $*" >> "$NOTES_FIXTURE/calls.log"'
  export TMUX_CLOSE="$SANDBOX/bin/tmux-close-here"
  "$AQ" add --project game --slug older "the run that ended" >/dev/null
  "$AQ" add --project game --slug newer "the run there now" >/dev/null
  "$AQ" move older running >/dev/null
  "$AQ" move newer running >/dev/null
  "$AQ" set older session=lab:game-agent-13 origin=run row=game:gm-1 started=2026-12-31T13:31:12Z >/dev/null
  "$AQ" set newer session=lab:game-agent-13 origin=run row=game:gm-2 started=2026-12-31T14:07:07Z >/dev/null
  "$AQ" move older review >/dev/null
  run "$AQ" return older --why "back to its row"
  assert_success
  assert_output --partial "left lab:game-agent-13 open: newer, started after this item, records it"
  assert_not_called 'here -L lab session game-agent-13'
  run "$AQ" return newer --why "back to its row"
  assert_success
  assert_output --partial "killed session game-agent-13"
  assert_called 'here -L lab session game-agent-13'
  # negative control: a later item on another server's session of the same name does not spare it.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project game --slug first "first" >/dev/null
  "$AQ" add --project game --slug elsewhere "on the hub server" >/dev/null
  "$AQ" move first running >/dev/null
  "$AQ" move elsewhere running >/dev/null
  "$AQ" set first session=lab:game-agent-14 origin=run row=game:gm-3 started=2026-12-31T13:00:00Z >/dev/null
  "$AQ" set elsewhere session=hub:game-agent-14 origin=run row=game:gm-4 started=2026-12-31T14:00:00Z >/dev/null
  run "$AQ" return first --why "back to its row"
  assert_success
  assert_called 'here -L lab session game-agent-14'
}

@test "a session that takes or lands an item by hand records its account; a --sid claim and a queued add do not" {
  # the account is the accounts file's name for the config dir, never the dir's basename
  export CLAUDE_ACCT_CONFIG="$SANDBOX/accounts"
  printf 'main -\nbnb /h/.claude-bnb\nmax4 /h/.claude-max4\n' > "$CLAUDE_ACCT_CONFIG"
  CLAUDE_CONFIG_DIR=/h/.claude-bnb CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --running --slug hand "taken by hand"
  [ "$(field "$(item running hand)" account)" = bnb ]
  CLAUDE_CODE_SESSION_ID=sid-a "$AQ" add --project game --priority high --slug later "queued for another session"
  f="$(item queued later)"
  [ -z "$(field "$f" account)" ]
  # fleet-dispatch start claims with --sid and sets the account it launched on itself
  "$AQ" claim later --sid sid-d >/dev/null
  [ -z "$(field "$f" account)" ]
  # agent-land from a hand session on the default config dir: main (its own claim takes the item: running)
  CLAUDE_CODE_SESSION_ID=sid-b "$AQ" claim later >/dev/null
  f="$(item running later)"
  [ "$(field "$f" account)" = main ]
  # the first account recorded stays
  CLAUDE_CONFIG_DIR=/h/.claude-max4 CLAUDE_CODE_SESSION_ID=sid-c "$AQ" claim later >/dev/null
  [ "$(field "$f" account)" = main ]
  [ "$(field "$f" sessions)" = "sid-d sid-b sid-c" ]
  # an item another harness worked keeps no account when a Claude session lands it
  "$AQ" add --project game --slug cx "worked by codex"
  "$AQ" set cx agent=codex >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-e "$AQ" claim cx >/dev/null
  [ -z "$(field "$(item queued cx)" account)" ]
}

@test "an urgent or high plan item asks for its start at once, a normal or low one waits its turn; AGENT_QUEUE_START=0 only queues; a dispatch hold only queues" {
  run "$AQ" add --project game --mode plan --slug p1 "plan this"
  assert_success
  assert_asked 'start p1'
  AGENT_QUEUE_START=0 run "$AQ" add --project game --mode plan --slug p3 "plan later"
  assert_success
  refute_asked 'start p3'
  run "$AQ" add --project game --slug o1 "one shot"
  refute_asked 'start o1'
  # A low plan item waits for a dispatch pass; an urgent one still starts.
  run "$AQ" add --project game --mode plan --priority low --slug lp "plan, low"
  assert_success
  assert_output --partial 'lp is low priority, so a dispatch pass starts it in its turn'
  refute_asked 'start lp'
  [ -f "$(item queued lp)" ]
  # A normal one waits its turn too (priority.md: normal waits its turn).
  run "$AQ" add --project game --mode plan --priority normal --slug np "plan, normal"
  assert_success
  assert_output --partial 'np is normal priority, so a dispatch pass starts it in its turn'
  refute_asked 'start np'
  run "$AQ" add --project game --mode plan --priority urgent --slug up "plan, urgent"
  assert_asked 'start up'
  # 2026-11-12: an urgent plan item started under the human's dispatch hold.
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" set dispatch --by human --until "+12 hours" "next queue" >/dev/null
  run "$AQ" add --project game --mode plan --priority urgent --slug held "plan, held"
  assert_success
  assert_output --partial 'so held stays queued for the next dispatch pass'
  refute_asked 'start held'
  [ -f "$(item queued held)" ]
  # ar-12399: a restore walk holds an add as it holds a pass (fleet-dispatch's dispatch_hold), with no hold set.
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" release dispatch --by human >/dev/null
  echo activating > "$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  run "$AQ" add --project game --mode plan --priority urgent --slug restoring "plan, restoring"
  assert_success
  assert_output --partial 'a restore walk is reopening sessions'
  assert_output --partial 'so restoring stays queued for the next dispatch pass'
  refute_asked 'start restoring'
  [ -f "$(item queued restoring)" ]
}

@test "an urgent oneshot from the human starts at add; high, a machine filer's urgent, a dispatched session's urgent and a held urgent do not (ar-2944)" {
  story_notes; unset AGENT_CALLER_FAKE # the human at a terminal
  run "$AQ" add --project game --priority urgent --slug u1 "fix it now"
  assert_success
  assert_asked 'start u1'
  # negative controls
  run "$AQ" add --project game --priority high --slug h1 "soon"
  refute_asked 'start h1'
  run "$AQ" add --project game --priority urgent --from shepherd --slug s1 "shepherd red"
  refute_asked 'start s1'
  # an unattended session took the default from: a hand start would skip the load gates
  AGENT_CALLER_FAKE='{"kind":"dispatch","item":"u1","claude":true}' AGENT_QUEUE_ITEM=u1 run "$AQ" add --project game --priority urgent --slug d1 "a session's urgent"
  assert_success
  refute_asked 'start d1'
  # Held work from the human waits on its board row with its gate (ar-10197): nothing starts.
  run "$AQ" add --project level --priority urgent --tags at:23:59 --slug n1 "tonight"
  assert_failure 5
  assert_output --partial 'held n1 -> level:'
  refute_asked 'start n1'
  "$AQ" add --project level --running --slug par "parent" >/dev/null
  run "$AQ" add --project level --priority urgent --after par --slug a1 "after parent"
  assert_failure 5
  assert_output --partial 'held a1 -> level:'
  assert_output --regexp '#after/lv-[0-9]+'
  refute_asked 'start a1'
}

@test "the human's want added at hand starts at add; the same add without --want, a dispatched session's want and a low want do not" {
  story_notes
  unset AGENT_CALLER_FAKE # each add below goes through admission itself, as a real session's does
  run "$AQ" add --project game --want human --slug w1 "the human asked for this"
  assert_success
  assert_asked 'start w1'
  # negative controls
  run "$AQ" add --project game --priority high --slug w0 "an agent idea"
  assert_success
  refute_asked 'start w0'
  # a dispatched session (its item not origin hand) is not the human: admission files it on the board
  "$AQ" set w1 origin=run >/dev/null
  run env AGENT_CALLER_FAKE='{"kind":"session","item":"w1","claude":true}' AGENT_QUEUE_ITEM=w1 "$AQ" add --project level --want human --slug wd "a dispatched session's want"
  assert_failure 5
  assert_output --partial 'only the board fills the queue'
  [ -z "$(item queued wd)" ]
  refute_asked 'start wd'
  run "$AQ" add --project game --want human --priority low --slug wl "a low want"
  assert_success
  refute_asked 'start wl'
}

@test "an add from the human's interactive session starts at add at high; a dispatched session, a headless one, a terminal add and a low one do not (ar-4452)" {
  story_notes
  export AGENT_CALLER_FAKE='{"kind":"human","claude":true}'
  run "$AQ" add --project game --priority high --slug i1 "my own task"
  assert_success
  assert_asked 'start i1'
  # NEGATIVE CONTROLS
  run env AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true}' "$AQ" add --project game --priority high --slug i2 "headless"
  refute_asked 'start i2'
  run env -u AGENT_CALLER_FAKE "$AQ" add --project game --priority high --slug i3 "terminal"
  refute_asked 'start i3'
  "$AQ" set i1 origin=hand >/dev/null
  run env AGENT_CALLER_FAKE='{"kind":"human","claude":true,"item":"i1","origin":"hand"}' AGENT_QUEUE_ITEM=i1 "$AQ" add --project game --priority high --slug i4 "dispatched"
  refute_asked 'start i4'
  run "$AQ" add --project game --priority low --slug i5 "low"
  assert_success
  refute_asked 'start i5'
}

@test "a headless Claude run with no queue item is not the human: its add goes to the board, its urgent never starts, its --want is refused (ar-3887)" {
  story_notes
  unset AGENT_QUEUE_ITEM
  # ar-12286: a --running add is refused with 2 when no claude session resolves, and written when one does.
  export AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true}'
  run "$AQ" add --project game --running --slug hn "a runner with no session"
  assert_failure 2
  assert_output --partial "needs the calling agent's session"
  [ -z "$(item running hn)" ]
  export AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true,"session":"hs1"}'
  run "$AQ" add --project game --want human --slug hw "a runner claims the human's want"
  assert_failure
  assert_output --partial 'a headless Claude run has no human at hand'
  [ -z "$(item queued hw)" ]
  run "$AQ" add --project level --priority urgent --slug hu "a runner's urgent"
  assert_failure 5
  assert_output --partial 'only the board fills the queue'
  [ -z "$(item queued hu)" ]
  refute_asked 'start hu'
  run "$AQ" add --project level --from human --priority high --slug hf "a runner names the human"
  assert_failure 5
  [ -z "$(item queued hf)" ]
  # A headless run's own record still goes in, from session's default, and starts nothing.
  run "$AQ" add --project game --running --slug hr "a runner's record of its own work"
  assert_success
  refute_asked 'start hr'
  # NEGATIVE CONTROLS: the same want from the human's interactive session and from an SDK host's entrypoint
  run env AGENT_CALLER_FAKE='{"kind":"human","claude":true}' "$AQ" add --project game --want human --slug cw "the human's want"
  assert_success
  assert_asked 'start cw'
  run env AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true}' "$AQ" add --project game --want human --slug tw "an SDK host's want"
  assert_failure
  [ -z "$(item queued tw)" ]
}

@test "start_at_add says each outcome: a low item, a start asked for and one that could not be (ar-4452)" {
  story_notes; unset AGENT_CALLER_FAKE # the human at a terminal
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  run "$AQ" add --project game --want human --priority low --slug l1 "a low want"
  assert_success
  assert_output --partial 'l1 is low priority'
  : > "$AGENT_QUEUE_DIR/events"   # no dir, so no event can be written
  run "$AQ" add --project game --want human --slug f1 "a start that cannot be asked for"
  assert_success
  assert_output --partial 'f1 could not be asked to start now'
  [ -f "$(item queued f1)" ]
  rm "$AGENT_QUEUE_DIR/events"
  # NEGATIVE CONTROL
  run "$AQ" add --project game --want human --slug ok1 "a start that works"
  assert_asked 'start ok1'
  assert_output --partial 'ok1 is asked to start now'
  refute_output --partial 'could not be asked'
  refute_output --partial 'waits its turn'
  # The dispatch log is gone: nothing writes it.
  [ ! -e "$FLEET_DISPATCH_DIR/log.md" ] || fail "agent-queue wrote the retired dispatch log"
}

@test "add --plan starts each urgent or high phase whose wait is met once the chain is written; a low plan, a machine filer's, a dry run and AGENT_QUEUE_START=0 only queue (ar-2944)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"; unset AGENT_CALLER_FAKE # the human at a terminal
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two (after 1; needs one)' '- [ ] P3 three' > "$SANDBOX/ch.md"
  run "$AQ" add --plan "$SANDBOX/ch.md" --project level --slug ch
  assert_success
  assert_asked 'start ch-p1'
  assert_asked 'start ch-p3'
  # P2 names P1, so it is its own row gated on P1's (ar-10518), and does not start;
  # P3 is unmarked, so it starts beside P1 (ar-10422).
  assert_line "held ch-p2 -> level:lv-2 (#after/lv-1)"
  refute_asked 'start ch-p2'
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/lo.md"
  run "$AQ" add --plan "$SANDBOX/lo.md" --project game --priority low --slug lo
  assert_success
  refute_asked 'start lo-p1'
  assert_line 'agent-queue: lo.md is low priority, so a dispatch pass starts it in its turn'
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two (independent)' > "$SANDBOX/rs.md"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/rs.md" --project game --from research:x --slug rs
  assert_success
  refute_asked 'start rs-p'
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/dr.md"
  run "$AQ" add --plan "$SANDBOX/dr.md" --project game --slug dr --dry-run
  assert_success
  refute_asked 'start dr-p1'
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/q0.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/q0.md" --project game --slug q0
  refute_asked 'start q0-p1'
}

@test "a start at add sets, moves, claims and records its run on one file in running, the new session's show between (plan cheerful-stardust P12)" {
  # fleet-dispatch start's queue writes in its order (startfresh.rs record: the set and move, the claim, store log-lane's
  # lane_run), the launched session's preflight show first, as wt new starts it before the record.
  run "$AQ" add --project game --mode plan --slug p1 "plan this"
  assert_success
  assert_equal "$(asked)" "start p1"
  local i=p1
  export AGENT_QUEUE_LOCK_WAIT=1
  "$AQ" show "$i" --json >/dev/null
  "$AQ" set "$i" session=lab:agent-1 account=main origin=hand model=opus agent=claude routed= >/dev/null
  "$AQ" move "$i" running >/dev/null
  "$AQ" claim "$i" --sid sid-s >/dev/null
  "$AQ" set "$i" lane_run=run1 >/dev/null
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-p1.md 2>/dev/null)" ] || fail "a copy of p1 is still queued"
  f="$(item running p1)"
  [ "$(field "$f" session)" = lab:agent-1 ]
  [ "$(field "$f" sessions)" = sid-s ]
  [ "$(field "$f" lane_run)" = run1 ]
  [ -n "$(field "$f" started)" ]
}

@test "an item in two active states stops every command that resolves it, naming both files, and writes neither; one copy again works (plan cheerful-stardust P12)" {
  "$AQ" add --project game --slug twin "one item"
  q="$(item queued twin)"
  "$AQ" move twin running >/dev/null
  r="$(item running twin)"
  # the stale copy a rewrite renamed back after the move (P0's start, 2026-11-29)
  cp -- "$r" "$q"
  run "$AQ" set twin note=x
  assert_failure
  assert_output --partial 'twin is one item in 2 active files'
  assert_output --partial "$q"
  assert_output --partial "$r"
  refute_output --partial 'twin: note=x'
  [ -z "$(field "$q" note)" ] && [ -z "$(field "$r" note)" ] || fail "a set wrote a copy of the twin"
  run "$AQ" claim twin --sid sid-t
  assert_failure
  [ -z "$(field "$q" sessions)" ] && [ -z "$(field "$r" sessions)" ] || fail "a claim wrote a copy of the twin"
  # an add asks whether the slug is queued through the same lookup: no third copy
  run "$AQ" add --project game --slug twin "again"
  assert_failure
  assert_equal "$(find "$AGENT_QUEUE_DIR" -name '*-twin.md' | wc -l)" 2
  rm -- "$q"
  run "$AQ" set twin note=x
  assert_success
  [ "$(field "$r" note)" = x ]
}

@test "AQ_LOCKED or AQ_HELD from the environment takes no lock's place (plan cheerful-stardust P12)" {
  "$AQ" add --project game --slug solo "one item"
  f="$(item queued solo)"
  # A write under another holder's lock waits on it (75 at the wait's end) and writes nothing, whatever its
  # environment says: the fail-closed write the bash item_write_ok guard checked, now the verbs' own lock (P94).
  exec {held}>"$AGENT_QUEUE_DIR/.lock"
  flock -x "$held"
  AQ_LOCKED=1 AQ_HELD=excl AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" move solo running {held}>&-
  assert_failure 75
  AQ_LOCKED=1 AQ_HELD=excl AGENT_QUEUE_LOCK_WAIT=1 run "$AQ" set solo note=x {held}>&-
  exec {held}>&-
  assert_failure 75
  [ -f "$f" ] || fail "a move with AQ_LOCKED from the environment took no lock"
  [ -z "$(field "$f" note)" ] || fail "a set with AQ_LOCKED from the environment took no lock"
}
