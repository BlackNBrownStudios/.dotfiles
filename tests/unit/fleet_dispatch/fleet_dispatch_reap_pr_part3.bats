#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 164 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_reap_pr'


# 2026-11-21 to 12-06: audio is not cloned on razer-laptop, so its kblack0610/audio#20 had no remote to name a
# forge and went to gh, "Could not resolve to a Repository" on every pass (au-33). The map's forgejo slug names it.
@test "reap: a pr: whose repo has no checkout here is read from the forge its project-map forgejo slug names, never gh (au-33)" {
  fj_item open success
  project audio beta -
  jq '.forges.forgejo = "git.example.test" | .trackers.audio.forgejo = "kblack0610/audio"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" &&
    mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  started_item fix-au lab:audio-agent-1 run '' human running audio
  AQ_PR_PROVEN=1 agent-queue set fix-au pr=kblack0610/audio#12 >/dev/null
  run cmd_reap
  assert_output --partial 'review queue item fix-au (PR kblack0610/audio#12 open'
  grep -qx 'https://git.example.test/api/v1/repos/kblack0610/audio/pulls/12' "$NOTES_FIXTURE/fj.urls" || fail "Forgejo not asked"
  run grep -c '^gh pr view 12 -R kblack0610/audio' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a ref no tracker's forgejo slug spells exactly (case is the forge's mark) is still gh's.
  started_item fix-gh lab:audio-agent-2 run '' human running audio
  AQ_PR_PROVEN=1 agent-queue set fix-gh pr=Kblack0610/audio#12 >/dev/null
  run cmd_reap
  grep -q '^gh pr view 12 -R Kblack0610/audio' "$NOTES_FIXTURE/calls.log" || fail "gh not asked for a GitHub-cased ref"
  grep -q 'queue item fix-gh left: could not read PR Kblack0610/audio#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # NEGATIVE CONTROL: a map host not on SO_FORGEJO_HOSTS is never called; the ref stays gh's, as an unlisted remote's does.
  rm -f "$NOTES_FIXTURE/fj.urls"
  started_item fix-host lab:audio-agent-3 run '' human running audio
  AQ_PR_PROVEN=1 agent-queue set fix-host pr=kblack0610/audio#12 >/dev/null
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted map host was called"
  grep -q 'queue item fix-host left: could not read PR kblack0610/audio#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
}


@test "reap: a Forgejo PR on a host not listed is never asked (no token leaves) and the item is left; a bare pr: needs its Item stamp" {
  fj_item merged success
  SO_FORGEJO_HOSTS=git.other.test run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  [ ! -e "$NOTES_FIXTURE/fj.urls" ] || fail "an unlisted host was called"
  grep -q 'queue item fix-crash left: could not read PR o/game#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # a bare number is read from the project's checkout, and only a PR whose body stamps the item counts
  agent-queue set fix-crash pr=12 >/dev/null
  fj_pr merged "$OID" 'Item: other-item'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  fj_pr merged
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" ok
}


# 2026-11-29: a headless run parked its item in review on a red PR, its pane the replay viewer, and
# reap read that live pane as the owner, so no fix-ci came for 4 days (ar-4101, ar-4026, #3557).
@test "reap: a headless run's red PR parked in review on its replay gets a fix-ci owner and the replay closes; a live pane with no replay mark, or a report with no PR, keeps it" {
  pr_item OPEN
  printf '%s\n' '{"harnesses": {"paid": {"launcher": "opencode", "sandbox": "pub"}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: the same live pane with no replay record or mark is a session that may still own it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  printf 'lab\tgame-agent-1\t\n' > "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1"
  echo fix-crash > "$NOTES_FIXTURE/tmux.option.game-agent-1.@headless"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_called "tmux-close -L lab session game-agent-1"
  [ ! -e "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1" ] || fail "the replay's record outlived its close"
  # NEGATIVE CONTROL: a report-only run parked in review (no PR) on its replay waits for its review, never closed ok.
  started_item rep lab:game-agent-rep '' '' human review
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/review/*-rep.md
  agent-queue set rep report=/tmp/rep.md >/dev/null
  printf 'lab\tgame-agent-rep\t\n' > "$FLEET_DISPATCH_DIR/replay/rep@game-agent-rep"
  echo rep > "$NOTES_FIXTURE/tmux.option.game-agent-rep.@headless"
  echo game-agent-rep >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show rep --json | jq -r .state)" review
  assert_not_called "tmux-close -L lab session game-agent-rep"
}


# 2026-12-05: P1's session handed .dotfiles#4709 off at 19:27 and idled at its prompt; its cancelled image job sat 14h (ar-7748).
@test "reap: a review item its run handed off on its PR gets its owner while the Claude idles in its pane, or a lost pane record holds it" {
  pr_item OPEN
  stub agent-panel 'exit 0'
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  # NEGATIVE CONTROL: a live session parked on its PR with no handoff is idle at its PR and keeps it.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_not_called "tmux-close -L lab session game-agent-1"
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  # A session that will not close is left for the next pass: two agents never work one PR.
  stub tmux-close 'exit 1'
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_called "tmux-close -L lab session game-agent-1"
  grep -q 'closed game-agent-1: queue item fix-crash was handed off' "$FLEET_DISPATCH_JOURNAL"
  # The same handoff with its tmux server gone and a lost pane record holding the session: restore owes it nothing.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review --end handoff >/dev/null
  printf 'OPEN - %s FAIL\n' 2222222222222222222222222222222222222222 > "$NOTES_FIXTURE/pr.state"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  run cmd_reap
  assert_success
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 222222222222'
}


# 2026-11-09: 16 of 20 PRs parked in review were red and nothing restarted them.
@test "reap: a red PR parked in review gets a fix-ci owner twice per head, then one agent row, no page (ar-4765); a new head starts again" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  assert_output --partial 'review queue item fix-crash'
  # checks still running or none: it stays parked, no owner
  for ci in PENDING NONE; do
    fix_ended "$h1" "$ci"
    run cmd_reap
    assert_success
    assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  done
  fix_ended "$h1" FAIL
  agent-queue set fix-crash mode=plan >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries, .mode] | join("|")')" "queued|1 $h1|oneshot"
  # its brief is the fix, on the PR's own branch, and it never merges
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_line --index 0 '/fix-ci o/game#12'
  assert_output --partial 'gh pr checkout 12 -R o/game'
  assert_output --partial 'fix-ci try 1 of 2'
  assert_output --partial 'run agent-queue move fix-crash review'
  refute_output --partial 'Run agent-land in the foreground'
  echo '{"harnesses": {"opencode": {"headless": true}}}' > "$SANDBOX/h.json"; HARNESSES=$SANDBOX/h.json
  run item_brief "$(agent-queue show fix-crash --json)" opencode
  assert_line --index 0 'Read ~/.claude/skills/fix-ci/SKILL.md and follow it for PR o/game#12.'
  # the fix session pushed and it is red again: the second try
  fix_ended "$h2" FAIL
  run cmd_reap
  assert_output --partial 'try 2 of 2'
  # spent: one ask keyed by its PR, which its own row waits on, and no new board row (ar-9811, ar-11992).
  # NEGATIVE CONTROL: before ar-4765 this was a human-sheet row and a page; before ar-9811, a #red #escalate row.
  fix_ended "$h2" FAIL
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h2:0:12} after 2 fix-ci tries, ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h2 fix"
  grep -q '^blocker: fleet-dispatch/game:pr-game-12$' "$HOME"/.agent/asks/*/"$id".md || fail "ask $id is not keyed by its PR"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
  assert_equal "$(grep -c 'ptask game add' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  # a push moved the head and it is red: the count starts again
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial 'try 1 of 2'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "queued|"
}

# The reap acts on its start-of-pass snapshot, minutes old by the time it reaches an item: one started again since
# its handoff is no longer handed off, and its live session is not closed (ar-9667). NEGATIVE CONTROL: with no read
# before tmux-close, the snapshot's handoff closed it.
@test "reap: a handed-off review item no longer handed off by the time the pass reaches it keeps its live session (ar-9667)" {
  pr_item OPEN
  stub agent-panel 'exit 0'
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  agent-queue() { [ "$1 ${2-}" != 'show fix-crash' ] || sed -i '/^awaiting:/d' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md; command agent-queue "$@"; }
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
}

# taken_over <sed script> -- fix-crash is handed off on its red PR, and after the reap's snapshot (hooked on reap_prs,
# which runs right after it) item `later` takes its session name, its header edited by <sed script>.
taken_over() {
  TAKE=$1
  pr_item OPEN
  stub agent-panel 'exit 0'
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"'
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  eval "real_$(declare -f reap_prs)"
  reap_prs() {
    started_item later lab:game-agent-1
    sed -i "$TAKE" "$AGENT_QUEUE_DIR"/running/*-later.md
    real_reap_prs "$@"
  }
}

# A session name is a worktree slot's, so a run started during the pass can take a handed-off item's: ar-11136's close
# killed ar-11195's 67 s old run on razer-laptop (2026-12-22, ar-11265). NEGATIVE CONTROL: with no fresh read of the
# queue before tmux-close, that run was closed. A start here records host: as this machine's name (state), which
# reap_archive read as another machine's, so it archived the slot under that run.
@test "reap: a handed-off review item whose session name a later run took during the pass leaves that run's session and tree (ar-11265)" {
  taken_over 's/^started: .*/started: 2030-01-01T00:00:00Z\nhost: state/'
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
  assert_not_called "wt archive game-agent-1"
  # This item's own run is gone all the same: its red PR gets an owner.
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show later --json | jq -r .state)" running
}

# A running item on the session is live there whatever its start reads or Claude it shares: ar-11358's handoff close
# ended plesa-wlak-me-through-expressive-p119's run two minutes after it took lab:dotfiles-agent-56 on razer-laptop
# (2026-12-23, ar-11491). NEGATIVE CONTROL: with session_reused's rule (a later start, no shared Claude) as the read
# before the close, both runs here were closed.
@test "reap: a handed-off review item leaves its reused session open while any running item records it (ar-11491)" {
  taken_over 's/^started: .*/started: 2000-01-01T00:00:00Z/'
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
  assert_output --partial 'fix-ci queue item fix-crash (PR o/game#12 red at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show later --json | jq -r .state)" running
}

@test "reap: a handed-off review item leaves its session open to a running item that shares its Claude (ar-11491)" {
  taken_over 's/^agent: claude$/agent: claude\nsessions: c1/'
  sed -i 's/^agent: claude$/agent: claude\nsessions: c0 c1/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
}

# The start (startfresh.rs record) writes session: and then moves the item to running, so a run mid-start reads queued with no started.
@test "reap: a handed-off review item whose session name a start still recording holds leaves that session open (ar-11265)" {
  taken_over '/^started: /d'
  reap_prs() {
    started_item later lab:game-agent-1 '' '' '' queued
    sed -i "$TAKE" "$AGENT_QUEUE_DIR"/queued/*-later.md
    real_reap_prs "$@"
  }
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
}

# NEGATIVE CONTROL: with any failure of the check read as "no other holder", a fleet binary older than this bash (its
# store refuses the op with 64) closed the later run's session.
@test "reap: a handed-off review item whose holder check fails leaves the session open and says so (ar-11265)" {
  taken_over 's/^started: .*/started: 2030-01-01T00:00:00Z/'
  eval "real_$(declare -f dispatch_store)"
  dispatch_store() { [ "$1" != session-reused ] || return 64; real_dispatch_store "$@"; }
  logline() { printf '%s\n' "$*"; }
  run cmd_reap
  assert_success
  assert_not_called "tmux-close -L lab session game-agent-1"
  assert_output --partial 'left game-agent-1 open: whether another item holds it did not read (rc 64, queue item fix-crash)'
}

# A start whose move to running failed leaves its item queued with session: set (startfresh.rs record). NEGATIVE CONTROL: with
# that record read as a holder at the start of the pass, the live run was settled and a second agent put on its red PR.
@test "reap: a live review item is not ended by a queued item's leftover record of its session name (ar-11265)" {
  pr_item OPEN
  stub agent-panel 'exit 0'
  fix_ended 1111111111111111111111111111111111111111 FAIL
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  started_item later lab:game-agent-1 '' '' '' queued
  run cmd_reap
  assert_success
  refute_output --partial 'fix-ci queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}

@test "reap: a Forgejo branch PR is looked for only among the PRs updated since its head was committed, a PR opened seconds ago or left by a restarted run is still found (ar-9665)" {
  fj_branch_item
  SO_FORGEJO_PAGE=2
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; cat >/dev/null
p=${url##*page=}; [ -f "$NOTES_FIXTURE/fj.page$p" ] && exec cat "$NOTES_FIXTURE/fj.page$p"; echo "[]"'
  local now it head
  now=$(date +%s)
  # The run's head was committed a day ago; the item restarted 10 minutes ago and pushed nothing new.
  head=$(GIT_COMMITTER_DATE="@$((now - 86400))" git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t commit-tree -p "$WORK" -m old "$WORK^{tree}")
  it=$(agent-queue show tk --json | jq -c --arg b "work@$head" --arg s "$(date -u -d "@$((now - 600))" +%FT%TZ)" '.branch = $b | .started = $s')
  # ago <seconds ago> [zone] -> a Forgejo updated_at; the forge writes its own zone, so some use +01:00.
  ago() { TZ=${2:-UTC} date -d "@$((now - $1))" +%FT%T%:z | sed 's/+00:00$/Z/'; }
  fjpr() { fj_pr_json "$1" false open "$2" "${4:-$head}" | jq -c --arg u "$3" '. + {updated_at: $u}'; }
  # Opened seconds ago: page 1, and page 1 already reaches PRs last touched before the commit (less the skew), so it is the only page read.
  printf '[%s,%s]' "$(fjpr 9 work "$(ago 5)")" "$(fjpr 8 other "$(ago 172800 Etc/GMT-1)")" > "$NOTES_FIXTURE/fj.page1"
  printf '[%s]' "$(fjpr 5 other "$(ago 200000)")" > "$NOTES_FIXTURE/fj.page2"
  run branch_pr "$it"
  assert_success
  assert_output "o/game#9"
  grep -q 'sort=recentupdate' "$NOTES_FIXTURE/fj.urls" || fail 'the list was not read most recently updated first'
  refute grep -q 'page=2' "$NOTES_FIXTURE/fj.urls"
  # The restarted run's PR, last touched 20 hours ago, long before its start, is found on page 2; page 3 is past the commit.
  printf '[%s,%s]' "$(fjpr 9 other "$(ago 5)")" "$(fjpr 8 other "$(ago 7200 Etc/GMT-1)")" > "$NOTES_FIXTURE/fj.page1"
  printf '[%s,%s]' "$(fjpr 7 work "$(ago 72000)")" "$(fjpr 6 other "$(ago 172800)")" > "$NOTES_FIXTURE/fj.page2"
  printf '[%s]' "$(fjpr 5 other "$(ago 200000)")" > "$NOTES_FIXTURE/fj.page3"
  : > "$NOTES_FIXTURE/fj.urls"
  run branch_pr "$it"
  assert_success
  assert_output "o/game#7"
  grep -q 'page=2' "$NOTES_FIXTURE/fj.urls" || fail 'page 2 was not read'
  refute grep -q 'page=3' "$NOTES_FIXTURE/fj.urls"
  # NEGATIVE CONTROL: a head the checkout does not have reads every page, as before, so a PR past any cutoff is found.
  local gone=0123456789abcdef0123456789abcdef01234567
  printf '[%s,%s]' "$(fjpr 7 other "$(ago 72000)")" "$(fjpr 6 other "$(ago 172800)")" > "$NOTES_FIXTURE/fj.page2"
  printf '[%s]' "$(fjpr 5 work "$(ago 200000)" "$gone")" > "$NOTES_FIXTURE/fj.page3"
  : > "$NOTES_FIXTURE/fj.urls"
  run branch_pr "$(jq -c --arg b "work@$gone" '.branch = $b' <<<"$it")"
  assert_success
  assert_output "o/game#5"
  grep -q 'page=3' "$NOTES_FIXTURE/fj.urls" || fail 'page 3 was not read'
  refute grep -q 'sort=recentupdate' "$NOTES_FIXTURE/fj.urls"
}
