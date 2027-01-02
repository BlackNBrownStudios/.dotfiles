#!/usr/bin/env bats
# agent-land: after the merge: the stowed checkout, the PR store, deploy and after-merge items, and a --partial landing across several PRs.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

@test "live: after the merge proof, the stowed checkout of this repo is fast-forwarded in the background and said" {
  printf '~: the pass runs in the background; its result is logged to ~/.cache/dotfiles-autopull/autopull.log\n' >"$NOTES_FIXTURE/autopull.out"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'live: ~: the pass runs in the background; its result is logged to ~/.cache/dotfiles-autopull/autopull.log'
  printf '%s\n' '~/.dotfiles: fast-forwarded main 01234567..fedcba98' '~: rebuilt agent-web (cargo build --release)' >"$NOTES_FIXTURE/autopull.out"
  run "$LAND" 42 --item ship
  assert_line 'live: ~: rebuilt agent-web (cargo build --release)'
  run grep 'pr merge 42\|^dotfiles-autopull' "$LOG"
  assert_line --index 0 --partial 'pr merge 42'
  assert_line --index 1 'dotfiles-autopull --now . --bg'
}

@test "live: a repo that is not a stowed checkout gets no line" {
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'live:'
  assert_line 'landed #42'
}

@test "live: a failing autopull never fails the landing" {
  printf '1\n' >"$NOTES_FIXTURE/autopull.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  DOTFILES_AUTOPULL="$SANDBOX/no-such-autopull" run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
}

@test "prs: after the merge the PR store refreshes that repo; a failed refresh is said and never fails the landing, an unlisted repo is said and filed once" {
  run "$LAND" 42 --item ship
  assert_success
  run grep '^schedules-sync' "$LOG"
  assert_output 'schedules-sync sync-prs o/r'
  # the store reads the repo, so a fix(ledger) row agent-land filed for it retires (P6)
  run grep -c '^notes ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/r:unlisted --keep$' "$LOG"
  assert_output 1
  printf '1\n' >"$NOTES_FIXTURE/ss.rc"; echo 'o/r: HTTP 502' >"$NOTES_FIXTURE/ss.err"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'prs: o/r not refreshed (o/r: HTTP 502); its next poll reads the merge'
  assert_line 'landed #42'
  printf '3\n' >"$NOTES_FIXTURE/ss.rc"
  : >"$LOG"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial 'prs: o/r is in no schedules-sync repos list'
  assert_line 'prs: filed on the agent-runtime outbox'
  assert_line 'landed #42'
  run grep -c '^notes ptask agent-runtime --owner agent add --why runtime-fault fix(ledger): o/r is in no schedules-sync repos list.* --origin agent-land --cause ledger:o/r:unlisted$' "$LOG"
  assert_output 1
  run grep -c 'agent retire' "$LOG"
  assert_output 0
  printf '3\n' >"$NOTES_FIXTURE/ptask.agent.add.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'prs: its row is already open on agent-runtime, or the item that owns it holds it'
  printf '1\n' >"$NOTES_FIXTURE/ptask.agent.add.rc"; echo 'board locked' >"$NOTES_FIXTURE/ptask.agent.added"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'prs: could not file it on agent-runtime (board locked)'
  assert_line 'landed #42'
}

@test "mirror: a GitHub merge POSTs mirror-sync on the Forgejo pull mirror the project map names, after the merge (ar-8672)" {
  forgejo
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"github":"O/R","forgejo_mirror":"o/r"}}}\n' >"$SANDBOX/map.json"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  assert_line 'mirror: forgejo.example/o/r has fedcba98'
  assert_line --index -1 'landed #42'
  run grep -c '^curl POST mirror-sync$' "$LOG"
  assert_output 1
  [ "$(grep -n 'pr merge 42' "$LOG" | cut -d: -f1)" -lt "$(grep -n '^curl POST mirror-sync$' "$LOG" | cut -d: -f1)" ]
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --repo O/R --item ship --dry-run
  assert_line --partial 'mirror: POST forgejo.example/o/r/mirror-sync on Forgejo, then read it for the merge commit, up to 7 times 5s apart'
}

@test "mirror: the POST only queues the pull, so the mirror is read for the merge commit until it has it, bounded (ar-8672)" {
  forgejo
  fake_sleep
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"github":"o/r","forgejo_mirror":"o/r"}}}\n' >"$SANDBOX/map.json"
  echo 2 >"$NOTES_FIXTURE/fj.mirror.lacks"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  assert_line 'mirror: forgejo.example/o/r has fedcba98'
  run grep -c '^curl GET git/commits/fedcba9876543210fedcba9876543210fedcba98$' "$LOG"
  assert_output 3
  run grep -c '^sleep 5$' "$LOG"
  assert_output 2
  : >"$LOG"
  echo 99 >"$NOTES_FIXTURE/fj.mirror.lacks"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  assert_line 'mirror: asked forgejo.example/o/r to sync, and it still lacks fedcba98 after 30s; a job that reads it may see the old main'
  assert_line --index -1 'landed #42'
  run grep -c '^curl GET git/commits/' "$LOG"
  assert_output 7
}

@test "mirror: a refused or unsendable mirror-sync is said and never fails the landing (ar-8672)" {
  forgejo
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"github":"o/r","forgejo_mirror":"o/r"}}}\n' >"$SANDBOX/map.json"
  echo '{"message":"user should have a permission to write to a repo"}' >"$NOTES_FIXTURE/fj.mirror.refuse"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  assert_line 'mirror: forgejo.example/o/r not synced (user should have a permission to write to a repo); it pulls on its own interval'
  assert_line --index -1 'landed #42'
  SO_FORGEJO_HOSTS='' SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  assert_line 'mirror: forgejo.example/o/r not synced (forgejo.example is not in SO_FORGEJO_HOSTS, forgejo.example/o/r unread); it pulls on its own interval'
  assert_line --index -1 'landed #42'
}

@test "mirror: no POST for a repo the project map names no mirror for, nor for a Forgejo PR (ar-8672)" {
  forgejo
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"github":"o/r"},"y":{"github":"o/other","forgejo_mirror":"o/r"}}}\n' >"$SANDBOX/map.json"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'mirror:'
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --repo o/r --item ship --dry-run
  refute_output --partial 'mirror:'
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"github":"o/r","forgejo_mirror":"o/r"}}}\n' >"$SANDBOX/map.json"
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  SO_PROJECT_MAP="$SANDBOX/map.json" run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'mirror:'
  run grep -c 'mirror-sync' "$LOG"
  assert_output 0
}

# ledger_gate <notes exit> listed|unlisted <repo key>: the shipped gate, with a notes that logs its argv to notes.calls and exits so.
ledger_gate() {
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\necho "$*" >>"%s"\n[ %d -eq 0 ] || echo "board locked" >&2\nexit %d\n' "$SANDBOX/notes.calls" "$1" "$1" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  gate_alone '{}' ledger "${@:2}"
}

@test "prs: the agent store is said and filed on no board, a repo beside it still is (ar-7236)" {
  run ledger_gate 0 unlisted forge.example/o/.agent
  assert_success
  assert_output --partial 'is the agent store'
  [ ! -e "$SANDBOX/notes.calls" ]
  run ledger_gate 0 unlisted forge.example/o/other
  assert_output --partial 'prs: filed on the agent-runtime outbox'
  run grep -c 'ptask agent-runtime --owner agent add' "$SANDBOX/notes.calls"
  assert_output 1
}

@test "prs: a listed repo retires only its own ledger cause's row; a refused retire is said, never fails (P6)" {
  run ledger_gate 1 listed o/r
  assert_success
  assert_output 'prs: the agent-runtime fix(ledger) row for o/r was not retired (board locked)'
  run cat "$SANDBOX/notes.calls"
  assert_output 'ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/r:unlisted --keep'
}

# aq_add_stub: the sandbox agent-queue logs each add's argv to aq.add, one call a line, and answers as the real one
# does for a slug it already holds ("already in the queue", exit 1) or $SANDBOX/aq.add.rc says, and logs the
# caller kind agent-panel gave it to aq.pull; other verbs run for real.
aq_add_stub() {
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the gates call the queue in process (kept.rs)
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
if [ "\$1" = add ]; then
  slug=\$(printf '%s\n' "\$@" | grep -A1 -x -- --slug | tail -1)
  ! grep -qxF "\$slug" "$SANDBOX/aq.slugs" 2>/dev/null || { echo "agent-queue: already in the queue: \$slug" >&2; exit 1; }
  # aq.norunner: this host has no stowed runner conf, so a job add is refused as the real one refuses it (ar-10744)
  [ ! -e "$SANDBOX/aq.norunner" ] || ! printf '%s\n' "\$@" | grep -qx -- --run || { echo "agent-queue: --run names no agentctl runner: deploy-step has no /h/.config/agentctl/agents/deploy-step.conf" >&2; exit 1; }
  # aq.afterfail: an item the add waits on is gone, so the queue refuses its --after (hc-2345)
  [ ! -e "$SANDBOX/aq.afterfail" ] || ! printf '%s\n' "\$@" | grep -qx -- --after || { echo "agent-queue: --after gone: no item has that slug" >&2; exit 1; }
  printf '%s\n' "\${*%%\$'\n'*}" >>"$SANDBOX/aq.add"
  printf '%s\n---\n' "\${@: -1}" >>"$SANDBOX/aq.task"
  agent-panel caller --json | jq -r .kind >>"$SANDBOX/aq.pull"
  rc=\$(cat "$SANDBOX/aq.add.rc" 2>/dev/null || echo 0)
  [ "\$rc" -ne 0 ] || echo "\$slug" >>"$SANDBOX/aq.slugs"
  [ "\$rc" -ne 1 ] || echo "agent-queue: store locked" >&2
  exit "\$rc"
fi
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
}

# step_cmds <name>...: programs on the sandbox PATH, so a step that starts with one reads as a command line on any host.
# It also makes the PR one of o/.dotfiles, whose slugs the tests below spell out.
step_cmds() {
  local c
  # a name the sandbox already stubs (notes) keeps its stub, which logs its calls
  for c; do [ -e "$SANDBOX/bin/$c" ] || { printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/$c"; chmod +x "$SANDBOX/bin/$c"; }; done
  echo https://github.com/o/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
}

# ar-4887: #3249 left `notes projects --migrate unity-core-playground` in a sentence for after its deploy, and nobody ran it.
@test "deploy: each After deploy: line of the merged body is added as its own item, once, waiting on the steps above it; a failed add never fails the landing (ar-4887)" {
  local s1 s2
  s1=after-deploy-42-$(printf '%s' 'notes projects --migrate game' | sha1sum | cut -c1-7)-dotfiles
  s2=after-deploy-42-$(printf '%s' 'systemctl --user restart notes-web' | sha1sum | cut -c1-7)-dotfiles
  aq_add_stub; step_cmds notes systemctl
  # NEGATIVE CONTROL: a step said in a sentence (#3249's form), a fenced or quoted line, and a placeholder add nothing
  printf '%s\n' 'The change.' '' 'After the new binary is deployed, run notes projects --migrate game.' '```' 'After deploy: <command>' '```' \
    '> After deploy: quoted' 'After deploy: <command>' 'After deploy: none' 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'deploy:'
  [ ! -e "$SANDBOX/aq.add" ]
  printf 'The change.\n\nAfter deploy: notes projects --migrate game\r\nAfter deploy:   systemctl --user restart notes-web  \n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=ship run "$LAND" 42
  assert_success
  assert_line "deploy: added $s1 as a job (deploy-step $s1): notes projects --migrate game"
  # the second waits on the first: deploy-step takes same-second items in slug order, and #7474's closing check ran before the step above it
  assert_line "deploy: added $s2 as a job (deploy-step $s2), after $s1: systemctl --user restart notes-web"
  assert_line 'landed #42'
  run cat "$SANDBOX/aq.add"
  # ar-7354: hc-1300, an untagged after-deploy apply, ran on razer-laptop, which has no ansible, age key or fleet ssh
  # ar-10195: a command step is a deploy-step job item, run with no Claude session
  assert_line --index 0 "add --project dotfiles --priority high --from item:ship --slug $s1 --tags needs:cluster --mode job --run deploy-step $s1 check(deploy): notes projects --migrate game (left by o/.dotfiles#42)"
  assert_line --index 1 "add --project dotfiles --priority high --from item:ship --slug $s2 --tags needs:cluster --mode job --run deploy-step $s2 --after $s1 check(deploy): systemctl --user restart notes-web (left by o/.dotfiles#42)"
  # it goes in as agent-land's own pull: a board-only add went to the outbox and never ran (ar-5865)
  run grep -cx land "$SANDBOX/aq.pull"
  assert_output 2
  # a re-run of the landing adds neither again, though a step was put above them meanwhile
  printf 'The change.\n\nAfter deploy: systemctl --user restart notes-web\nAfter deploy: notes projects --migrate game\n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: $s1 already queued: notes projects --migrate game"
  assert_line "deploy: $s2 already queued: systemctl --user restart notes-web"
  run grep -c . "$SANDBOX/aq.add"
  assert_output 2
  # a full queue files the step on the board, and that is said
  : >"$SANDBOX/aq.slugs"; echo 5 >"$SANDBOX/aq.add.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: $s2 filed on the dotfiles board, the queue takes it from there: systemctl --user restart notes-web"
  # an add that fails is said with the add to run by hand, and the landing stands
  : >"$SANDBOX/aq.slugs"; echo 1 >"$SANDBOX/aq.add.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial "deploy: not added (agent-queue: store locked): agent-queue add --project dotfiles --priority high --from item:ship --slug $s1 --tags 'needs:cluster' --mode job --run 'deploy-step $s1'"
  assert_line 'landed #42'
}

# ar-10744: #6480 landed on hp-victus before deploy-step.conf's stow link and the job add was refused. ar-12015: going in
# again as a session took a slot for one command, so the step is kept as an outbox row instead.
@test "deploy: a job add refused for its runner is kept as an outbox row, its hold the row's #at/ gate, never a session item (ar-10744, ar-12015, ar-12177)" {
  local s1
  s1=after-deploy-42-$(printf '%s' 'notes projects --migrate game' | sha1sum | cut -c1-7)-dotfiles
  aq_add_stub; step_cmds notes; touch "$SANDBOX/aq.norunner"
  printf 'The change.\n\nAfter deploy: notes projects --migrate game\nAfter deploy: at:2027-01-21T09:30 notes sync\nAfter deploy: at:18:30 notes doctor\n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'as a session'
  assert_line "deploy: warning: $s1 refused for its runner: agent-queue: --run names no agentctl runner: deploy-step has no /h/.config/agentctl/agents/deploy-step.conf"
  assert_line --regexp '^deploy: a job the queue refused for its runner, so a row, not a session: #agent #p:dotfiles check\(deploy\): notes projects --migrate game \(left by o/\.dotfiles#42 merge [0-9a-f]+\) #high #size/s #needs/cluster$'
  assert_line 'landed #42'
  [ ! -e "$SANDBOX/aq.add" ]
  # ar-12177: the row's hold was read back from the item's at/ tag, which the row writer finds no gate in, so the row could start at once
  assert_line --regexp 'so a row, not a session: .*check\(deploy\): notes sync .*#needs/cluster #at/2027-01-21/0930$'
  assert_line --regexp 'so a row, not a session: .*check\(deploy\): notes doctor .*#needs/cluster #at/1830$'
  # a second landing, the runner there by then, adds no job beside the row
  rm "$SANDBOX/aq.norunner"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'deploy: row already filed: notes projects --migrate game'
  assert_line 'deploy: row already filed: notes sync'
  assert_line 'deploy: row already filed: notes doctor'
  [ ! -e "$SANDBOX/aq.add" ]
  # NEGATIVE CONTROL: a refusal that is not the runner's (a locked store) files no row, and is said with the job add
  agent-queue set ship deploy_rows= >/dev/null
  : >"$LOG"; echo 1 >"$SANDBOX/aq.add.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial "deploy: not added (agent-queue: store locked): agent-queue add --project dotfiles --priority high --from item:ship --slug $s1 --tags 'needs:cluster' --mode job --run 'deploy-step $s1'"
  run grep -c '^notes outbox add' "$LOG"
  assert_output 0
}

# ar-8144: #4923's `agent-usage burn --since 2026-12-09` step was added ungated on 12-07, and its session found no data.
@test "deploy: a step that leads with an at: tag is held until then, the tag on the item and out of its step (ar-8144)" {
  # a prose line reaches deploy_steps only on a PR merged outside agent-land (deploy-cmd refuses it before a merge), so it is recorded MERGED
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  local s1
  s1=after-deploy-42-$(printf '%s' 'agent-usage burn --since 2026-12-09' | sha1sum | cut -c1-7)-dotfiles
  aq_add_stub; step_cmds agent-usage notes
  printf 'The change.\n\nAfter deploy: at:2026-12-10T09:00 agent-usage burn --since 2026-12-09\nAfter deploy: at:  notes doctor\nAfter deploy: at:2026-13-10 notes check\nAfter deploy: at:2026-13-01T09:00 notes verify\nAfter deploy: at:18:30 notes sync\n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: added $s1 as a job (deploy-step $s1): agent-usage burn --since 2026-12-09"
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 "add --project dotfiles --priority high --from item:ship --slug $s1 --tags needs:cluster at/2026-12-10/0900 --mode job --run deploy-step $s1 check(deploy): agent-usage burn --since 2026-12-09 (left by o/.dotfiles#42)"
  # a time of day holds as well
  assert_line --index 1 --partial "--tags needs:cluster at/1830 --mode job --run deploy-step after-deploy-42-"
  assert_equal "${#lines[@]}" 2
  # NEGATIVE CONTROL: a held step is no wait for the steps below it, which would sit until its hold
  [[ ${lines[1]} != *--after* ]] || fail "the 18:30 step waits on the held step above it: ${lines[1]}"
  # NEGATIVE CONTROL: a bare at: and a month agent-queue would refuse, with a time or without, are no hold, so each line is kept whole and ungated, never lost: as no command, an outbox row (ar-12015)
  run grep '^notes outbox add -- ' "$LOG"
  assert_line --index 0 --regexp '^notes outbox add -- #agent #p:dotfiles check\(deploy\): at:  notes doctor \(left by o/.dotfiles#42 merge [0-9a-f]+\) #high #size/s #needs/cluster$'
  assert_line --index 1 --partial 'check(deploy): at:2026-13-10 notes check (left by o/.dotfiles#42 merge '
  assert_line --index 2 --partial 'check(deploy): at:2026-13-01T09:00 notes verify (left by o/.dotfiles#42 merge '
  assert_equal "${#lines[@]}" 3
}

# ar-10279: trader#414's at:2027-01-21 check was queued ungated, the date left in its step, and started on 2026-12-18.
# ar-12015: a step in words is an outbox row, its hold the row's #at/ gate, never a session item.
@test "deploy: a step in words held to a date with no time is an outbox row gated for that date's 00:00 (ar-10279, ar-12015)" {
  # a prose line reaches deploy_steps only on a PR merged outside agent-land (deploy-cmd refuses it before a merge), so it is recorded MERGED
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  aq_add_stub; step_cmds notes
  printf 'The change.\n\nAfter deploy: at:2027-01-21 Check the trading attempt.\nAfter deploy: at:2027-01-28 Check the trading attempt.\nAfter deploy: at:2027-01-21 Check the trading attempt.\nAfter deploy: at:18:30 Check the hub panel.\n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --regexp '^deploy: a step in words, so a row, not a session: #agent #p:dotfiles check\(deploy\): Check the trading attempt\. \(left by o/\.dotfiles#42 merge [0-9a-f]+\) #high #size/s #needs/cluster #at/2027-01-21/0000$'
  [ ! -e "$SANDBOX/aq.add" ]
  # the same check a week later is its own row; the same line twice is one
  run grep '^notes outbox add -- ' "$LOG"
  assert_line --index 0 --partial '#needs/cluster #at/2027-01-21/0000'
  assert_line --index 1 --partial '#needs/cluster #at/2027-01-28/0000'
  # a time of day holds a row as well
  assert_line --index 2 --partial 'check(deploy): Check the hub panel. (left by o/.dotfiles#42 merge '
  assert_line --index 2 --partial '#needs/cluster #at/1830'
  assert_equal "${#lines[@]}" 3
  # a second landing of the same merge files none again: the outbox line may be triaged and its row closed by then
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'deploy: row already filed: Check the hub panel.'
  run grep -c '^notes outbox add -- ' "$LOG"
  assert_output 3
  # NEGATIVE CONTROL: with no record of them on the item, they are filed
  agent-queue set ship deploy_rows= >/dev/null
  run "$LAND" 42 --item ship
  run grep -c '^notes outbox add -- ' "$LOG"
  assert_output 6
}

# ar-10195: every After deploy: step cost a Claude session, a one-line restart or sync too.
@test "deploy: a step that is one command line goes in as a deploy-step job item, a step in words as an outbox row (ar-10195, ar-12015)" {
  local sj
  sj=after-deploy-42-$(printf '%s' 'true' | sha1sum | cut -c1-7)-dotfiles
  aq_add_stub; step_cmds notes
  printf '%s\n' 'The change.' '' 'After deploy: true' 'After deploy: Check the hub shows the new panel.' \
    'After deploy: run `notes doctor` and confirm it is clean' 'After deploy: no-such-tool-10195 --sync' \
    'After deploy: notes doctor, then confirm the count' 'After deploy: FOO=1 notes sync | grep -c ok' 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  # ar-12004: open, the prose lines stop the landing before the checks, so none goes in as a session item
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "deploy-cmd failed: \"After deploy: Check the hub shows the new panel.\": 'the' reads as prose"
  [ ! -e "$SANDBOX/aq.add" ]
  # a prose line reaches deploy_steps only on a PR merged outside agent-land (deploy-cmd refuses it before a merge), so it is recorded MERGED
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: added $sj as a job (deploy-step $sj): true"
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 "add --project dotfiles --priority high --from item:ship --slug $sj --tags needs:cluster --mode job --run deploy-step $sj check(deploy): true (left by o/.dotfiles#42)"
  assert_line --index 1 --partial "--mode job --run deploy-step after-deploy-42-"
  assert_equal "${#lines[@]}" 2
  # NEGATIVE CONTROL: words, a backticked command in a sentence, a first word on no PATH and a clause after a comma are no job: each is an outbox row, never a session item (ar-12015)
  run grep '^notes outbox add -- ' "$LOG"
  assert_line --index 0 --partial "#p:dotfiles check(deploy): Check the hub shows"
  assert_line --index 1 --partial "check(deploy): run \`notes doctor\`"
  assert_line --index 2 --partial "check(deploy): no-such-tool-10195"
  assert_line --index 3 --partial "check(deploy): notes doctor, then"
  assert_equal "${#lines[@]}" 4
  # the job's task carries the line deploy-step reads its repo, merge and step from
  run grep -m1 -F 'left this step for once its change is live: true' "$SANDBOX/aq.task"
  assert_success
  assert_output --regexp '^o/[.]dotfiles#42 \(merge [0-9a-f]+\) left this step for once its change is live: true$'
  # the job's slug is the item agent-queue files (no "." from the repo name)
  assert_equal "$sj" "after-deploy-42-$(printf '%s' 'true' | sha1sum | cut -c1-7)-dotfiles"
  # ar-10657: the same command step of a repo that is not stowed (home-config, platform) is a job too, and its
  # words a row
  rm -f "$SANDBOX/aq.add" "$NOTES_FIXTURE/url" "$NOTES_FIXTURE/origin.url"
  printf '%s\n' 'After deploy: true' 'After deploy: Check the hub shows the new panel.' '' 'Item: ship' 'Removed: none, a test body' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 --regexp '^add --project dotfiles .* --tags needs:cluster --mode job --run deploy-step after-deploy-42-[0-9a-f]{7}-r check\(deploy\): true \(left by o/r#42\)$'
  assert_equal "${#lines[@]}" 1
  run grep -c '^notes outbox add -- #agent #p:dotfiles check(deploy): Check the hub shows the new panel. (left by o/r#42 merge ' "$LOG"
  assert_output 1
}

# ar-10258: home-config#2514's `ssh <host> <cmd> '<arg>'` check lost its quotes on the remote shell, whose glob then
# exited 1 with "no matches found" on a healthy host.
@test "deploy: an ssh step with a quoted arg after the host draws a warning naming the safe form, on the landing and in its item (ar-10258)" {
  aq_add_stub; step_cmds ssh
  printf '%s\n' 'The change.' '' "After deploy: ssh hp-victus systemctl --user is-active 'agent-*'" \
    "After deploy: ssh hp-victus \"systemctl --user is-active 'agent-*'\"" "After deploy: ssh -p 22 hp-victus 'ls \"/x?\"'" \
    'After deploy: ssh hp-victus ls | grep -c "x?"' 'After deploy: notes doctor --tag "a b"' 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: warning: ssh hp-victus systemctl --user is-active 'agent-*': It passes a quoted arg after ssh <host>: ssh joins its args into one string the remote shell parses again, so the quotes are lost and a ? * [ or {} in it globs (no matches found on a healthy host, home-config#2514). Safe form: the whole remote command as one quoted word, ssh <host> \"<cmd with inner 'quotes'>\"."
  assert_line 'landed #42'
  # NEGATIVE CONTROL: the whole remote command quoted (with an option before the host), a quote only in a local pipe and a step with no ssh draw none
  assert_equal "$(grep -c '^deploy: warning:' <<<"$output")" 1
  # the step's item carries it too, so whoever runs or retries the step reads the safe form
  run awk '/It passes a quoted arg after ssh/ { print n + 0 } /^---$/ { n++ }' "$SANDBOX/aq.task"
  assert_output 0
}

# ar-5861: home-config merged 23 ansible role changes that reached no host until ConvergenceDrift fired on five.
@test "after-merge: a step the repo's after-merge file names for a changed path is added once per merge (ar-5861)" {
  local step='apply ansible to the drifted hosts' sha s
  sha=$(printf '%s' "$step" | sha1sum | cut -c1-7)
  s=after-merge-$sha-42-r
  printf '%s\n' '# a comment' '' "ansible/roles/,ansible/inventory.yml $step" 'docs/ never this one' 'lonely/' >"$NOTES_FIXTURE/after-merge"
  aq_add_stub
  # NEGATIVE CONTROL: a file outside every named path, or only a name's prefix, adds nothing
  printf '%s\n' ansible/README.md ansible/inventory.yml.bak apps/x.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'after-merge: added'
  [ ! -e "$SANDBOX/aq.add" ]
  printf '%s\n' apps/x.yaml ansible/roles/ci-host/tasks/main.yml ansible/inventory.yml >"$NOTES_FIXTURE/files"
  # another project's queued item for the same step text does not carry this repo's merge
  "$SANDBOX/bin/agent-queue.real" add --project other --slug "after-merge-$sha-40-other" 'check(deploy): theirs' >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $s: $step"
  assert_line "after-merge: .agent-land/after-merge line 'lonely/' names no step, skipped"
  assert_line 'landed #42'
  run cat "$SANDBOX/aq.add"
  # hc-1337: an apply needs rbw, SOPS and the hosts' keys, which only this machine holds, so its item never goes to a worker
  assert_output "add --project r --priority high --from item:ship --slug $s --tags needs:cluster check(deploy): $step (left by o/r#42)"
  # ar-8836: the title's kind ends in no PR (kinds.json exit), so a clean run closed with none reads unrated, not no-pr (fleet src/queue/outcome.rs)
  kind=${output#* --tags needs:cluster }; kind=${kind%%(*}
  jq -e --arg k "$kind" '.[$k].exit // "pr" | . != "pr"' "$REPO_ROOT/.config/fleet-dispatch/kinds.json" >/dev/null || fail "after-merge items are $kind, whose exit is pr"
  # ar-5865: without agent-land's pull the add went board-only to the outbox, and no apply ran
  run cat "$SANDBOX/aq.pull"
  assert_output land
  # a second landing of the same merge adds nothing more
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: $s already queued: $step"
}

# ar-10388: home-config#2535 changed apps/monitoring/helm-values.yaml while #2527's helm upgrade sat queued, so
# agent-land added none; that session upgraded to #2527's merge alone and closed ok, and #2535 never went live.
@test "after-merge: a merge changing apps/monitoring/helm-values.yaml queues its helm upgrade while an earlier merge's is still queued (ar-10388)" {
  local step="run the helm upgrade in apps/monitoring/helm-values.yaml's header at master" sha s
  sha=$(printf '%s' "$step" | sha1sum | cut -c1-7)
  s=after-merge-$sha-42-r
  printf '%s\n' "apps/monitoring/helm-values.yaml $step" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' apps/monitoring/helm-values.yaml apps/monitoring/kustomization.yaml >"$NOTES_FIXTURE/files"
  aq_add_stub
  # the earlier merge's item, queued and never started, as after-merge-8d11619-2527 was
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-41-r" 'check(deploy): earlier' >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "is still queued"
  assert_line "after-merge: added $s: $step"
  run cat "$SANDBOX/aq.add"
  assert_output "add --project r --priority high --from item:ship --slug $s --tags needs:cluster check(deploy): $step (left by o/r#42)"
  # NEGATIVE CONTROL: a merge that changes no listed path queues no upgrade, earlier item or not
  rm -f "$SANDBOX/aq.add"
  printf '%s\n' apps/monitoring/kustomization.yaml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'after-merge: added'
  [ ! -e "$SANDBOX/aq.add" ]
}

# ar-10657: home-config's mon-hel1 apply and helm upgrade steps had no Command:, so each merge to apps/monitoring/
# held a session slot (4 of 11 cluster checks running as sessions at once).
@test "after-merge: a step that is one command line goes in as a deploy-step job item, a step in words as a session item (ar-10657)" {
  local cmd='cd ansible && ./play playbooks/site.yml --limit mon-hel1 --check --diff && ./play playbooks/site.yml --limit mon-hel1'
  local words='apply ansible at master to mon-hel1, then prove it' tpl='cd ansible && ./play playbooks/site.yml --tags {role}' s1 s2 s3
  s1=after-merge-$(printf '%s' "$cmd" | sha1sum | cut -c1-7)-42-r
  s2=after-merge-$(printf '%s' "$words" | sha1sum | cut -c1-7)-42-r
  s3=after-merge-$(printf '%s' "$tpl" | sha1sum | cut -c1-7)-42-r
  printf '%s\n' "apps/monitoring/ $cmd" "apps/monitoring/,ansible/ $words" "ansible/inventory.yml $tpl" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' apps/monitoring/prometheus-rules.yaml ansible/inventory.yml >"$NOTES_FIXTURE/files"
  aq_add_stub
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $s1 as a job (deploy-step $s1): $cmd"
  assert_line "after-merge: added $s2: $words"
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 "add --project r --priority high --from item:ship --slug $s1 --tags needs:cluster --mode job --run deploy-step $s1 check(deploy): $cmd (left by o/r#42)"
  # NEGATIVE CONTROL: a step in words stays a session, which works out what to run
  assert_line --index 1 "add --project r --priority high --from item:ship --slug $s2 --tags needs:cluster check(deploy): $words (left by o/r#42)"
  # NEGATIVE CONTROL: a {role} template with no role-targets command stays a session, though it reads as one: its
  # roles (here all, from the inventory) are role-targets' to scope, never a wide apply run unchecked
  assert_line --index 2 "add --project r --priority high --from item:ship --slug $s3 --tags needs:cluster check(deploy): ${tpl//\{role\}/all} (left by o/r#42)"
  # the job's task carries the line deploy-step reads its repo, merge and step from, and no Command: line
  run grep -m1 -F 'leaves this step for every merge that changes' "$SANDBOX/aq.task"
  assert_output --regexp "^o/r#42 \(merge [0-9a-f]+\) changed apps/monitoring/prometheus-rules.yaml, .* that changes apps/monitoring/: cd ansible && "
  run grep -c '^Command:' "$SANDBOX/aq.task"
  assert_output 0
}

# hc-2345: home-config#2684's check polled for a value only that merge's own helm upgrade sets. agent-land filed the
# check first, it held the one deploy-step runner 40 minutes and timed out, and the upgrade ran 2 minutes later.
@test "deploy: an After deploy: job is filed after its merge's after-merge items and waits --after on them, added or already queued (hc-2345)" {
  # a prose line reaches deploy_steps only on a PR merged outside agent-land (deploy-cmd refuses it before a merge), so it is recorded MERGED
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  local apply='systemctl --user restart monitoring' check='notes doctor' words='Check the shards read 50.' sa sd sd2
  sa=after-merge-$(printf '%s' "$apply" | sha1sum | cut -c1-7)-42-dotfiles
  sd=after-deploy-42-$(printf '%s' "$check" | sha1sum | cut -c1-7)-dotfiles
  sd2=after-deploy-42-$(printf '%s' 'notes sync' | sha1sum | cut -c1-7)-dotfiles
  aq_add_stub; step_cmds notes systemctl
  printf '%s\n' "apps/monitoring/ $apply" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' apps/monitoring/helm-values.yaml >"$NOTES_FIXTURE/files"
  printf '%s\n' 'The change.' '' "After deploy: $check" "After deploy: $words" 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  # the apply goes in first, its slug in the queue's form for a repo with a dot (o/.dotfiles), and the check waits on it
  assert_line "after-merge: added $sa as a job (deploy-step $sa): $apply"
  assert_line "deploy: added $sd as a job (deploy-step $sd), after $sa: $check"
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 --partial -- "--slug $sa --tags needs:cluster --mode job --run deploy-step $sa check(deploy): $apply"
  assert_line --index 1 --partial -- "--slug $sd --tags needs:cluster --mode job --run deploy-step $sd --after $sa check(deploy): $check"
  # NEGATIVE CONTROL: a step in words is an outbox row, which holds no runner and takes no --after (ar-12015)
  assert_equal "${#lines[@]}" 2
  run grep -c "^notes outbox add -- #agent #p:dotfiles check(deploy): $words " "$LOG"
  assert_output 1
  # a re-run finds the apply already queued, and a new job step still waits on it
  printf '%s\n' 'The change.' '' 'After deploy: notes sync' 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: $sa already queued: $apply"
  assert_line "deploy: added $sd2 as a job (deploy-step $sd2), after $sa: notes sync"
  # NEGATIVE CONTROL: a merge that changes no after-merge path leaves its job step nothing to wait on
  printf '%s\n' docs/x.md >"$NOTES_FIXTURE/files"
  : >"$SANDBOX/aq.slugs"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: added $sd2 as a job (deploy-step $sd2): notes sync"
  # a wait the queue refuses costs the wait, never the step: it goes in again waiting on nothing, said
  printf '%s\n' apps/monitoring/helm-values.yaml >"$NOTES_FIXTURE/files"
  : >"$SANDBOX/aq.slugs"; touch "$SANDBOX/aq.afterfail"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: warning: $sd2 goes in waiting on nothing: agent-queue: --after gone: no item has that slug"
  assert_line "deploy: added $sd2 as a job (deploy-step $sd2): notes sync"
}

@test "deploy: an After deploy: job waits on an earlier merge's queued after-merge item that carries this merge's role (hc-2345)" {
  local tpl='apply ansible role {role}' check='notes doctor' sha sd
  sha=$(printf '%s' "$tpl" | sha1sum | cut -c1-7)
  sd=after-deploy-42-$(printf '%s' "$check" | sha1sum | cut -c1-7)-r
  aq_add_stub
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/notes"; chmod +x "$SANDBOX/bin/notes"
  printf '%s\n' "ansible/roles/ $tpl" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' ansible/roles/ci-host/tasks/main.yml >"$NOTES_FIXTURE/files"
  printf '%s\n' 'The change.' '' "After deploy: $check" 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-41-r" $'check(deploy): earlier\n\nRoles: ci-host time-sync' >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: after-merge-$sha-41-r still queued, applying ci-host, so it carries #42 too: apply ansible role ci-host"
  assert_line "deploy: added $sd as a job (deploy-step $sd), after after-merge-$sha-41-r: $check"
}

# ar-5918: the item named no role, and one queued for a role swallowed a later merge of another.
# hc-1185: one item a role, each naming the hosts and tags its apply runs.
# ar-10524: a role with a command is a deploy-step job item, which runs the command with --check --diff first.
@test "after-merge: a {role} step adds one item per changed role with its role-targets command, a job item when it has one, and a queued one carries only the roles it names (ar-5918, hc-1185, ar-10524)" {
  local tpl='apply ansible role {role}' sha
  sha=$(printf '%s' "$tpl" | sha1sum | cut -c1-7)
  s() { printf 'after-merge-%s-%s-%s-r' "$sha" "${2:-42}" "$(printf '%s' "$1" | sha1sum | cut -c1-5)"; }
  printf '%s\n' "ansible/roles/,ansible/inventory.yml $tpl" >"$NOTES_FIXTURE/after-merge"
  # role-targets runs in the merged commit's tree with the merge's files on stdin
  mkdir -p "$NOTES_FIXTURE/tree"
  cat >"$NOTES_FIXTURE/tree/targets.sh" <<'EOS'
sed -n 's|^ansible/roles/\([^/]*\)/.*|\1|p' | sort -u | while read -r r; do
  case "$r" in ghost) echo "# $r: no site.yml play applies it to an inventory host" ;;
  *) echo "cd ansible && ansible-playbook playbooks/site.yml --limit h-$r --tags $r  # $r" ;; esac
done
EOS
  printf '%s\n' '# the targets command' 'bash targets.sh' >"$NOTES_FIXTURE/role-targets"
  aq_add_stub
  # NEGATIVE CONTROL: a merge that touches no role and no other named path adds nothing
  printf '%s\n' ansible/README.md docs/roles/x.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'after-merge: added'
  [ ! -e "$SANDBOX/aq.add" ]
  # hc-1948: a role's markdown is read by no play, so a README-only role change adds nothing either
  printf '%s\n' ansible/roles/ci-host/README.md ansible/roles/README.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'after-merge: added'
  [ ! -e "$SANDBOX/aq.add" ]
  # two roles changed in one PR file two items, one each, each task naming its role and its command; a third whose README alone changed names none
  printf '%s\n' ansible/roles/time-sync/tasks/main.yml apps/x.yaml ansible/roles/ci-host/tasks/main.yml ansible/roles/ci-host/defaults/main.yml ansible/roles/ghost/tasks/main.yml ansible/roles/fleet-worker/README.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s ci-host) as a job (deploy-step $(s ci-host)): apply ansible role ci-host"
  assert_line "after-merge: added $(s time-sync) as a job (deploy-step $(s time-sync)): apply ansible role time-sync"
  # a role no play runs files no item: there is nothing to apply
  assert_line "after-merge: ghost reaches no host (no site.yml play applies it to an inventory host), so #42 adds no item for it"
  run cat "$SANDBOX/aq.add"
  assert_output "add --project r --priority high --from item:ship --slug $(s ci-host) --tags needs:cluster --mode job --run deploy-step $(s ci-host) check(deploy): apply ansible role ci-host (left by o/r#42)
add --project r --priority high --from item:ship --slug $(s time-sync) --tags needs:cluster --mode job --run deploy-step $(s time-sync) check(deploy): apply ansible role time-sync (left by o/r#42)"
  # the job's task carries the line deploy-step reads its repo and merge from
  run grep -m1 -F 'leaves this step for every merge that changes' "$SANDBOX/aq.task"
  assert_output --regexp '^o/r#42 \(merge [0-9a-f]+\) changed .* leaves this step for every merge that changes [^ ]+: apply ansible role '
  for r in ci-host time-sync; do
    run grep -cx "Roles: $r" "$SANDBOX/aq.task"
    assert_output 1
    run grep -cx "Command: cd ansible && ansible-playbook playbooks/site.yml --limit h-$r --tags $r" "$SANDBOX/aq.task"
    assert_output 1
  done
  # a second run on the same merge files nothing new
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: $(s ci-host) already queued: apply ansible role ci-host"
  run grep -c . "$SANDBOX/aq.add"
  assert_output 2
  # a role-targets command that fails is said, and the items still go out, with no command
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs" >"$SANDBOX/aq.task"
  printf '%s\n' 'echo broken >&2; exit 3' >"$NOTES_FIXTURE/role-targets"
  printf '%s\n' ansible/roles/ci-host/tasks/main.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: .agent-land/role-targets exited 3 (broken), so its roles' items carry no command"
  # NEGATIVE CONTROL: with no command the item is a session, which works out what to apply
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  run grep -c '^Command:' "$SANDBOX/aq.task"
  assert_output 0
  run cat "$SANDBOX/aq.add"
  refute_output --partial -- '--mode job'
  # NEGATIVE CONTROL: a command that does not read as one shell command line, or a role name that is not one word, stays a session with its Command: line
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs" >"$SANDBOX/aq.task"
  printf '%s\n' 'echo "then check the hosts by hand  # ci-host"' >"$NOTES_FIXTURE/role-targets"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  run grep -cx 'Command: then check the hosts by hand' "$SANDBOX/aq.task"
  assert_output 1
  run cat "$SANDBOX/aq.add"
  refute_output --partial -- '--mode job'
  # with no role-targets file the role items still go out, one each, with no command
  rm "$NOTES_FIXTURE/role-targets"
  # a queued item naming both roles carries the next merge of either
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-41-r" $'check(deploy): earlier\n\nRoles: ci-host time-sync' >/dev/null
  printf '%s\n' ansible/roles/ci-host/handlers/main.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: after-merge-$sha-41-r still queued, applying ci-host, so it carries #42 too: apply ansible role ci-host"
  [ ! -s "$SANDBOX/aq.add" ]
  # hc-1875: queued again after a start, it covers no role: the merge gets its own item
  "$SANDBOX/bin/agent-queue.real" move "after-merge-$sha-41-r" running >/dev/null
  "$SANDBOX/bin/agent-queue.real" move "after-merge-$sha-41-r" queued >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-39-r" $'check(deploy): earlier\n\nRoles: ci-host time-sync' >/dev/null
  # a role it does not name gets its own item naming only that role
  printf '%s\n' ansible/roles/ci-host/tasks/main.yml ansible/roles/fleet-worker/tasks/main.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s fleet-worker): apply ansible role fleet-worker"
  run grep -c . "$SANDBOX/aq.add"
  assert_output 1
  # a change outside a role directory (the inventory) can reach any role's hosts: one item for all, which the queued item does not cover
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  printf '%s\n' ansible/inventory.yml ansible/roles/ci-host/tasks/main.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added after-merge-$sha-42-r: apply ansible role all"
  run grep -c . "$SANDBOX/aq.add"
  assert_output 1
  # NEGATIVE CONTROL: the item for all roles carries no command, so it is a session
  run cat "$SANDBOX/aq.add"
  refute_output --partial -- '--mode job'
  # ar-10930: a group_vars change is the all item too; when role-targets prints a command for all, it is a check-only
  # deploy-step job, not a session per merge
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs" >"$SANDBOX/aq.task"
  printf '%s\n' "ansible/roles/,ansible/group_vars/ $tpl" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' 'echo "cd ansible && ./play playbooks/site.yml  # all"' >"$NOTES_FIXTURE/tree/all.sh"
  printf '%s\n' 'bash all.sh' >"$NOTES_FIXTURE/role-targets"
  printf '%s\n' ansible/group_vars/all.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added after-merge-$sha-42-r as a job (deploy-step after-merge-$sha-42-r): apply ansible role all"
  run cat "$SANDBOX/aq.add"
  assert_output "add --project r --priority high --from item:ship --slug after-merge-$sha-42-r --tags needs:cluster --mode job --run deploy-step after-merge-$sha-42-r check(deploy): apply ansible role all (left by o/r#42)"
  run grep -cx 'Command: cd ansible && ./play playbooks/site.yml' "$SANDBOX/aq.task"
  assert_output 1
  run grep -c 'Check only: deploy-step runs it with --check --diff on every host and applies nothing' "$SANDBOX/aq.task"
  assert_output 1
  # an After deploy: job does not wait on the all check, added or still queued: it applies nothing, and a dirty host
  # closes it failed, which would hold the job dead
  local sd
  sd=after-deploy-42-$(printf '%s' true | sha1sum | cut -c1-7)-r
  printf '%s\n' 'The change.' '' 'After deploy: true' 'Removed: none, a test body' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: after-merge-$sha-42-r already queued: apply ansible role all"
  assert_line "deploy: added $sd as a job (deploy-step $sd): true"
  printf 'The change and why.\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  rm "$NOTES_FIXTURE/role-targets"
  printf '%s\n' "ansible/roles/,ansible/inventory.yml $tpl" >"$NOTES_FIXTURE/after-merge"
  # a queued item with no Roles line (one filed by hand) covers no role, so the merge still gets its item
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-40-r" 'check(deploy): by hand' >/dev/null
  printf '%s\n' ansible/roles/fleet-worker/tasks/main.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s fleet-worker): apply ansible role fleet-worker"
  # a line naming one role's directory gives that role, and a role name with a quote passes whole
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  printf '%s\n' "ansible/roles/it's/ $tpl" >"$NOTES_FIXTURE/after-merge"
  printf '%s\n' "ansible/roles/it's/tasks/main.yml" >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial "after-merge: added after-merge-"
  assert_line --partial ": apply ansible role it's"
}

@test "after-merge: a role's own markdown names no role, its files/ markdown does, and beside another path the step still fires (hc-1948)" {
  local tpl='apply ansible role {role}' sha
  sha=$(printf '%s' "$tpl" | sha1sum | cut -c1-7)
  s() { printf 'after-merge-%s-%s-%s-r' "$sha" "${2:-42}" "$(printf '%s' "$1" | sha1sum | cut -c1-5)"; }
  printf '%s\n' "ansible/roles/,ansible/inventory.yml $tpl" 'ansible/ check ansible' >"$NOTES_FIXTURE/after-merge"
  aq_add_stub
  # NEGATIVE CONTROL: a README in any case, under either line's directory, adds neither step
  printf '%s\n' ansible/roles/ci-host/README.MD ansible/roles/README.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'after-merge: added'
  [ ! -e "$SANDBOX/aq.add" ]
  # markdown a task may copy (files/) is applied with its role
  printf '%s\n' ansible/roles/ci-host/README.md ansible/roles/ci-host/files/motd.md >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  # a README beside the inventory still reaches every role
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  printf '%s\n' ansible/roles/fleet-worker/README.md ansible/inventory.yml >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: added after-merge-$sha-42-r: apply ansible role all"
}

@test "partial landing holds after items and the board until the other repo lands" {
  legacy next "after: ship" --project dotfiles 'next phase'
  : >"$LOG"
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'board: left open until the final landing'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .merged] | join(" ")' <<<"$output")" 'running yes o/r#42 fedcba9876543210fedcba9876543210fedcba98'
  run agent-queue show next --json
  assert_equal "$(jq -r .hold <<<"$output")" 'after ship'
  run agent-queue next --json
  refute_output --partial '"slug":"next"'
  [ -z "$(board_calls)" ] || fail 'partial landing closed the row'
  # Repeating the first landing keeps one PR and never releases its dependents.
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r .pr <<<"$output")" o/r#42
  # The final PR comes from another checkout/repo and closes the one item.
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship --plan "$PLAN" --phase '6. agent-land'
  assert_success
  assert_line 'plan: ticked "6. agent-land"'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .merged] | join("|")' <<<"$output")" 'done||o/r#42 o/p#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
  run agent-queue show next --json
  assert_equal "$(jq -r '.hold // ""' <<<"$output")" ''
  run board_calls
  assert_output --partial 'done ship it --proof pr:o/p#43'
}

@test "a final landing keeps the earlier PR's merge it read when another writer drops merged: meanwhile (ar-9003)" {
  # NEGATIVE CONTROL: before ar-9003 this merged #43, then failed "no merge recorded for o/r#42", and only a
  # re-run closed the item (ar-8865: .dotfiles#5558 merged --partial, .dotfiles-private#418's first landing).
  run "$LAND" 42 --item ship --partial
  assert_success
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  # A writer lists #43 in pr: as it merges, with no merged=, so agent-queue set drops #42's merge. Appended to
  # the gh body here, not common.bash: fail-before runs this file against the base's helpers.
  cat >>"$NOTES_FIXTURE/gh.script" <<'EOF'
rc=$?
[ "$1 $2" != 'pr merge' ] || AQ_PR_PROVEN=1 agent-queue set ship 'pr=o/r#42 o/p#43' >/dev/null || exit 1
return "$rc"
EOF
  : >"$LOG"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'landed #43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.partial // ""), .pr, .merged] | join("|")' <<<"$output")" \
    'done||o/r#42 o/p#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
  # #42's merge comes from the start's read, never a forge lookup.
  run grep -c 'state,mergeCommit' "$LOG"
  assert_output 0
}

@test "an earlier PR recorded with no merge takes its merge commit from gh, so this PR is recorded beside it" {
  # NEGATIVE CONTROL: before ar-781 this merged #42, then failed "no merge recorded for o/p#1794"
  # and left #42 off the item (private #762, 2026-11-11).
  agent-queue set ship pr=o/p#1794 >/dev/null
  echo '{"state":"MERGED","mergeCommit":{"oid":"abcdef0123456789abcdef0123456789abcdef01"}}' >"$NOTES_FIXTURE/prior.json"
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
  run grep -c '^gh pr view 1794 -R o/p --json state,mergeCommit -q .mergeCommit.oid // .state$' "$LOG"
  assert_output 1
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .merged] | join("|")' <<<"$output")" \
    'running|yes|o/p#1794 o/r#42|abcdef0123456789abcdef0123456789abcdef01 fedcba9876543210fedcba9876543210fedcba98'
}

@test "an earlier PR on Forgejo takes its merge commit from Forgejo, not gh, so a GitHub PR's final landing closes the item" {
  # NEGATIVE CONTROL: before ar-6805 this failed "gh pr view o/hc#1641: Could not resolve to a PullRequest",
  # since gh asked the GitHub mirror for a Forgejo PR (ar-4011's home-config #1641 and #1422, 2026-11-30).
  forgejo
  mkdir -p "$SANDBOX/hc/.forgejo/workflows"
  : >"$SANDBOX/hc/.forgejo/workflows/mirror-to-github.yaml"
  export PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n --arg hc "$SANDBOX/hc" '{paths: {($hc): "hc"}}' >"$PROJECT_MAP_FILE"
  printf 'forgejo\norigin\n' >"$NOTES_FIXTURE/remotes"
  printf 'https://forgejo.example/o/hc.git\n' >"$NOTES_FIXTURE/forgejo.url"
  echo '{"number":1641,"state":"closed","merged":true,"merge_commit_sha":"abcdef0123456789abcdef0123456789abcdef01"}' >"$NOTES_FIXTURE/fj.prior.json"
  AQ_PR_PROVEN=1 agent-queue set ship pr=o/hc#1641 >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  run grep -c '^gh pr view 1641' "$LOG"
  assert_output 0
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .pr, .merged] | join("|")' <<<"$output")" \
    'done|o/hc#1641 o/r#42|abcdef0123456789abcdef0123456789abcdef01 fedcba9876543210fedcba9876543210fedcba98'
}

@test "an earlier PR mapped to a checkout of another repo is read from the repo it names, never that checkout's forge" {
  # The map sends o/hc to a Forgejo checkout whose remote is o/r: forge_pr::pr_dir maps a ref through its
  # project, so a sibling repo's ref could read a same-numbered PR on the wrong forge (ar-6805 review).
  forgejo
  mkdir -p "$SANDBOX/hc/.forgejo/workflows"
  : >"$SANDBOX/hc/.forgejo/workflows/mirror-to-github.yaml"
  export PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n --arg hc "$SANDBOX/hc" '{paths: {($hc): "hc"}}' >"$PROJECT_MAP_FILE"
  printf 'forgejo\norigin\n' >"$NOTES_FIXTURE/remotes"
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/forgejo.url"
  echo '{"number":1641,"state":"closed","merged":true,"merge_commit_sha":"abcdef0123456789abcdef0123456789abcdef01"}' >"$NOTES_FIXTURE/fj.prior.json"
  AQ_PR_PROVEN=1 agent-queue set ship pr=o/hc#1641 >/dev/null
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'queue item ship records o/hc#1641, which is OPEN'
  run grep -c '^gh pr view 1641 -R o/hc ' "$LOG"
  assert_output 1
  run grep -c 'pulls/1641' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "an earlier PR that is not merged refuses a final landing before the merge, leaving the PR and item untouched" {
  agent-queue set ship pr=o/p#1794 >/dev/null
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'queue item ship records o/p#1794, which is OPEN: land it first (agent-land 1794 --repo o/p --item ship --partial), then #42'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .pr, (.merged // ""), (.partial // "")] | join("|")' <<<"$output")" 'running|o/p#1794||'
}
