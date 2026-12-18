#!/usr/bin/env bats
# agent-land: after the merge: the stowed checkout, the PR store, deploy and after-merge items, and a --partial landing across several PRs.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 37 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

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

@test "prs: the agent store is said and filed on no board, a repo beside it still is (ar-7236)" {
  run bash -c 'source "$1"; f=$3; notes() { echo "$*" >>"$f"; }; unlisted_repo "$2"' _ "$REPO_ROOT/.local/src/agent-land/lib/gates.sh" forge.example/o/.agent "$SANDBOX/notes.calls"
  assert_success
  assert_output --partial 'is the agent store'
  [ ! -e "$SANDBOX/notes.calls" ]
  run bash -c 'source "$1"; f=$3; notes() { echo "$*" >>"$f"; }; unlisted_repo "$2"' _ "$REPO_ROOT/.local/src/agent-land/lib/gates.sh" forge.example/o/other "$SANDBOX/notes.calls"
  assert_output --partial 'prs: filed on the agent-runtime outbox'
  run grep -c 'ptask agent-runtime --owner agent add' "$SANDBOX/notes.calls"
  assert_output 1
}

@test "prs: a ledger cause is one repo's, so a listed repo retires only its own row; a refused retire is said, never fails (P6)" {
  run bash -c 'source "$1"; ledger_cause "o/r"; ledger_cause "forge.example/o/my repo--x"' _ "$REPO_ROOT/.local/src/agent-land/lib/gates.sh"
  assert_output $'ledger:o/r:unlisted\nledger:forge.example/o/my_repo-_x:unlisted'
  run bash -c 'source "$1"; source "$2"; notes() { echo "board locked" >&2; return 1; }; listed_repo o/r' _ "$REPO_ROOT/.local/src/agent-land/lib/core.sh" "$REPO_ROOT/.local/src/agent-land/lib/gates.sh"
  assert_success
  assert_output 'prs: the agent-runtime fix(ledger) row for o/r was not retired (board locked)'
}

# aq_add_stub: the sandbox agent-queue logs each add's argv to aq.add, one call a line, and answers as the real one
# does for a slug it already holds ("already in the queue", exit 1) or $SANDBOX/aq.add.rc says, and logs the
# caller kind agent-panel gave it to aq.pull; other verbs run for real.
aq_add_stub() {
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
if [ "\$1" = add ]; then
  slug=\$(printf '%s\n' "\$@" | grep -A1 -x -- --slug | tail -1)
  ! grep -qxF "\$slug" "$SANDBOX/aq.slugs" 2>/dev/null || { echo "agent-queue: already in the queue: \$slug" >&2; exit 1; }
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

# ar-4887: #3249 left `notes projects --migrate unity-core-playground` in a sentence for after its deploy, and nobody ran it.
@test "deploy: each After deploy: line of the merged body is added as its own item, once; a failed add never fails the landing (ar-4887)" {
  local s1 s2
  s1=after-deploy-42-$(printf '%s' 'notes projects --migrate game' | sha1sum | cut -c1-7)-r
  s2=after-deploy-42-$(printf '%s' 'systemctl --user restart notes-web' | sha1sum | cut -c1-7)-r
  aq_add_stub
  # NEGATIVE CONTROL: a step said in a sentence (#3249's form), a fenced or quoted line, and a placeholder add nothing
  printf '%s\n' 'The change.' '' 'After the new binary is deployed, run notes projects --migrate game.' '```' 'After deploy: <command>' '```' \
    '> After deploy: quoted' 'After deploy: <command>' 'After deploy: none' '' 'Item: ship' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'deploy:'
  [ ! -e "$SANDBOX/aq.add" ]
  printf 'The change.\n\nAfter deploy: notes projects --migrate game\r\nAfter deploy:   systemctl --user restart notes-web  \n\nItem: ship\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=ship run "$LAND" 42
  assert_success
  assert_line "deploy: added $s1: notes projects --migrate game"
  assert_line "deploy: added $s2: systemctl --user restart notes-web"
  assert_line 'landed #42'
  run cat "$SANDBOX/aq.add"
  # ar-7354: hc-1300, an untagged after-deploy apply, ran on razer-laptop, which has no ansible, age key or fleet ssh
  assert_line --index 0 "add --project dotfiles --priority high --from item:ship --slug $s1 --tags needs:cluster check(deploy): notes projects --migrate game (left by o/r#42)"
  assert_line --index 1 "add --project dotfiles --priority high --from item:ship --slug $s2 --tags needs:cluster check(deploy): systemctl --user restart notes-web (left by o/r#42)"
  # it goes in as agent-land's own pull: a board-only add went to the outbox and never ran (ar-5865)
  run grep -cx land "$SANDBOX/aq.pull"
  assert_output 2
  # a re-run of the landing adds neither again, though a step was put above them meanwhile
  printf 'The change.\n\nAfter deploy: systemctl --user restart notes-web\nAfter deploy: notes projects --migrate game\n\nItem: ship\n' >"$NOTES_FIXTURE/body"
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
  assert_line --partial "deploy: not added (agent-queue: store locked): agent-queue add --project dotfiles --priority high --from item:ship --slug $s1"
  assert_line 'landed #42'
}

# ar-8144: #4923's `agent-usage burn --since 2026-12-09` step was added ungated on 12-07, and its session found no data.
@test "deploy: a step that leads with an at: tag is held until then, the tag on the item and out of its step (ar-8144)" {
  local s1
  s1=after-deploy-42-$(printf '%s' 'agent-usage burn --since 2026-12-09' | sha1sum | cut -c1-7)-r
  aq_add_stub
  printf 'The change.\n\nAfter deploy: at:2026-12-10T09:00 agent-usage burn --since 2026-12-09\nAfter deploy: at:  notes doctor\nAfter deploy: at:2026-12-10 notes check\nAfter deploy: at:2026-13-01T09:00 notes verify\nAfter deploy: at:18:30 notes sync\n\nItem: ship\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "deploy: added $s1: agent-usage burn --since 2026-12-09"
  run cat "$SANDBOX/aq.add"
  assert_line --index 0 "add --project dotfiles --priority high --from item:ship --slug $s1 --tags needs:cluster at:2026-12-10T09:00 check(deploy): agent-usage burn --since 2026-12-09 (left by o/r#42)"
  # NEGATIVE CONTROL: a bare at:, a date with no time and a month agent-queue would refuse are no hold, so each line goes in whole and ungated, never lost
  assert_line --index 1 --partial "--tags needs:cluster check(deploy): at:  notes doctor (left by o/r#42)"
  assert_line --index 2 --partial "--tags needs:cluster check(deploy): at:2026-12-10 notes check (left by o/r#42)"
  assert_line --index 3 --partial "--tags needs:cluster check(deploy): at:2026-13-01T09:00 notes verify (left by o/r#42)"
  # a time of day holds as well
  assert_line --index 4 --partial "--tags needs:cluster at:18:30 check(deploy): notes sync (left by o/r#42)"
}

# ar-5861: home-config merged 23 ansible role changes that reached no host until ConvergenceDrift fired on five.
@test "after-merge: a step the repo's after-merge file names for a changed path is added once; one still queued carries the next merge (ar-5861)" {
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
  # ar-8836: the title's kind ends in no PR (kinds.json exit), so a clean run closed with none reads unrated, not no-pr (OUTCOME_JQ)
  kind=${output#* --tags needs:cluster }; kind=${kind%%(*}
  jq -e --arg k "$kind" '.[$k].exit // "pr" | . != "pr"' "$REPO_ROOT/.config/fleet-dispatch/kinds.json" >/dev/null || fail "after-merge items are $kind, whose exit is pr"
  # ar-5865: without agent-land's pull the add went board-only to the outbox, and no apply ran
  run cat "$SANDBOX/aq.pull"
  assert_output land
  # a step whose item from an earlier merge is still queued is not added again: it applies the base it starts on
  "$SANDBOX/bin/agent-queue.real" add --project r --slug "after-merge-$sha-41-r" 'check(deploy): earlier' >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: after-merge-$sha-41-r is still queued and carries #42 too: $step"
  run grep -c . "$SANDBOX/aq.add"
  assert_output 1
  # hc-1875: one queued again after a start (an apply waiting on an ask) resumes that run, so it carries no later merge
  : >"$SANDBOX/aq.add" >"$SANDBOX/aq.slugs"
  "$SANDBOX/bin/agent-queue.real" move "after-merge-$sha-41-r" running >/dev/null
  "$SANDBOX/bin/agent-queue.real" move "after-merge-$sha-41-r" queued >/dev/null
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "is still queued"
  assert_line "after-merge: added $s: $step"
  # a second landing of the same merge adds nothing more
  run "$LAND" 42 --item ship
  assert_success
  assert_line "after-merge: $s already queued: $step"
}

# ar-5918: the item named no role, and one queued for a role swallowed a later merge of another.
# hc-1185: one item a role, each naming the hosts and tags its apply runs.
@test "after-merge: a {role} step adds one item per changed role with its role-targets command, and a queued one carries only the roles it names (ar-5918, hc-1185)" {
  local tpl='apply ansible role {role}' sha
  sha=$(printf '%s' "$tpl" | sha1sum | cut -c1-7)
  s() { printf 'after-merge-%s-%s-%s-r' "$sha" "${2:-42}" "$(printf '%s' "$1" | sha1sum | cut -c1-5)"; }
  printf '%s\n' "ansible/roles/,ansible/inventory.yml $tpl" >"$NOTES_FIXTURE/after-merge"
  # role-targets runs in the merged commit's tree with the merge's files on stdin
  mkdir -p "$NOTES_FIXTURE/tree"
  cat >"$NOTES_FIXTURE/tree/targets.sh" <<'EOS'
sed -n 's|^ansible/roles/\([^/]*\)/.*|\1|p' | sort -u | while read -r r; do
  case "$r" in ghost) echo "# $r: no site.yml play applies it to an inventory host" ;;
  *) echo "ansible-playbook playbooks/site.yml --limit h-$r --tags $r  # $r" ;; esac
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
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  assert_line "after-merge: added $(s time-sync): apply ansible role time-sync"
  # a role no play runs files no item: there is nothing to apply
  assert_line "after-merge: ghost reaches no host (no site.yml play applies it to an inventory host), so #42 adds no item for it"
  run cat "$SANDBOX/aq.add"
  assert_output "add --project r --priority high --from item:ship --slug $(s ci-host) --tags needs:cluster check(deploy): apply ansible role ci-host (left by o/r#42)
add --project r --priority high --from item:ship --slug $(s time-sync) --tags needs:cluster check(deploy): apply ansible role time-sync (left by o/r#42)"
  for r in ci-host time-sync; do
    run grep -cx "Roles: $r" "$SANDBOX/aq.task"
    assert_output 1
    run grep -cx "Command: ansible-playbook playbooks/site.yml --limit h-$r --tags $r" "$SANDBOX/aq.task"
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
  assert_line "after-merge: added $(s ci-host): apply ansible role ci-host"
  run grep -c '^Command:' "$SANDBOX/aq.task"
  assert_output 0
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
  # The map sends o/hc to a Forgejo checkout whose remote is o/r: so_pr_dir maps a ref through its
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

@test "an open PR in another repo whose body names the item refuses a full landing before the merge; --partial lands" {
  # NEGATIVE CONTROL: before ar-2665 this merged #42 and closed ship while o/p#43, naming it, was still open,
  # so every item held after: ship started early (ar-2653: .dotfiles#2278 and .dotfiles-private#949, 2026-11-17).
  legacy next "after: ship" --project dotfiles 'next phase'
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"Work.\r\nItem: ship\r\n"},{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/p#43 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#43 with the full flags (agent-land 43 --repo o/p --item ship)'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.pr // ""), (.partial // "")] | join("|")' <<<"$output")" 'running||'
  # --partial is the split's first landing: it does not search, and leaves ship open, holding next.
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
  run grep -c '^gh search prs' "$LOG"
  assert_output 1
  run agent-queue show next --json
  assert_equal "$(jq -r .hold <<<"$output")" 'after ship'
}

@test "the split search counts only an open PR whose first Item: line is this item, never this PR itself" {
  # A slug that only starts with ship, an Item: line after another, a body with none, and #42 itself.
  printf '%s' '[{"number":7,"repository":{"nameWithOwner":"o/p"},"body":"Item: ship-two"},{"number":8,"repository":{"nameWithOwner":"o/p"},"body":"Item: other\nItem: ship"},{"number":9,"repository":{"nameWithOwner":"o/p"},"body":null},{"number":42,"repository":{"nameWithOwner":"O/R"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "an open Forgejo PR whose body names the item refuses a full GitHub landing; a failed Forgejo search refuses too" {
  # NEGATIVE CONTROL: before ar-646 the split search read GitHub only, so public #4351 closed ar-7141 while
  # Forgejo .dotfiles-private#103, naming it, stayed open; its settings rows never merged and the shepherd
  # exited 1 on every run (2026-12-01).
  forgejo
  printf '%s' '[{"number":103,"repository":{"full_name":"o/p"},"body":"Rows.\r\nItem: ship\r\n"},{"number":7,"repository":{"full_name":"o/p"},"body":"Item: ship-two"}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'o/p#103 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#103 with the full flags (agent-land 103 --repo o/p --item ship)'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  rm "$NOTES_FIXTURE/fj.search.json"
  touch "$NOTES_FIXTURE/fj.search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: '
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  rm "$NOTES_FIXTURE/fj.search.fail"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "a Forgejo issues/search that times out, on a later page or on the pair's owner, refuses the full landing with a non-zero exit (ar-9877)" {
  # Pins the refusal agent-land 5902 was reported to miss (2026-12-15): no PR names the item here, so a timeout read as an
  # empty list, a later page dropped, or the private owner's search skipped would land and exit 0. Its transcript was not
  # reachable, so this pins the Forgejo paths; the GitHub search's failure is "a failed split search refuses the full landing".
  forgejo
  jq -nc '[range(50) | {number: (. + 100), repository: {full_name: "o/p"}, body: "Item: other"}]' >"$NOTES_FIXTURE/fj.search.json"
  for page in 1 2; do
    echo "page=$page" >"$NOTES_FIXTURE/fj.search.timeout"
    : >"$LOG"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: curl: (28) Operation timed out'
    refute_output --partial 'item: ship done'
    run grep -c "^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=$page\$" "$LOG"
    assert_output 1
    run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
    assert_failure
  done
  # A public dotfiles landing: the PR's own owner answers, the private repo's Forgejo user times out.
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  echo '[]' >"$NOTES_FIXTURE/fj.search.json"
  echo owner=me >"$NOTES_FIXTURE/fj.search.timeout"
  : >"$LOG"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: curl: (28) Operation timed out'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=org&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=me&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a public dotfiles landing also searches the private repo's Forgejo owner, so its open private PR refuses a full landing (ar-8414)" {
  # NEGATIVE CONTROL: before ar-8414 the split search read only the PR's own owner, the public repo's GitHub org,
  # so public #5212 and #5221 closed merry-wondering-gizmo P4 and P6 while private #332 and #333, held by the
  # Forgejo user, were open (2026-12-08).
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":332,"repository":{"full_name":"me/.dotfiles-private"},"body":"Rows.\nItem: ship\n"}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'me/.dotfiles-private#332 is open and names ship, which a full landing would close'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=me&limit=50&page=1$' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a private dotfiles landing also searches the public repo's GitHub owner, so its open public PR refuses a full landing (ar-8414)" {
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'org/.dotfiles#5212 is open and names ship, which a full landing would close'
  run grep -c '^gh search prs --owner org ' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "a dotfiles landing refuses while the pair repo holds a branch named for the item with no PR, and it lands once the PR exists (ar-8778)" {
  # NEGATIVE CONTROL: before ar-8778 the split search saw only open PRs, so ar-8413 closed on public #5420 while its
  # private half sat pushed on ar-8413-compact-bound with no PR, turning the private queue doc red (2026-12-10).
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  printf 'aaaa\trefs/heads/ship-compact-bound\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'pub has ship-compact-bound pushed with no PR, so ship'"'"'s other half is not open'
  assert_output --partial 'land #42 --partial'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run grep -c '^git -C .*/pub ls-remote --heads origin ship ship-\*$' "$LOG"
  assert_output 1
  # the branch's PR, in any state, is its half: the landing closes the item
  printf '%s' '[{"number":385,"url":"https://github.com/org/.dotfiles/pull/385","state":"MERGED","headRefOid":"aaaa"}]' >"$NOTES_FIXTURE/recent.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:me/.dotfiles-private#42'
}

@test "the unopened-branch gate lets a landing through with no such branch, a partial landing, or another repo (ar-8778)" {
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  # a nested head only tail-matches the pattern: it is no branch of this item
  printf 'bbbb\trefs/heads/wip/ship-x\n\ncccc\trefs/heads/wip/ship\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship
  assert_success
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  item ship 'board:dotfiles:ship it' agent
  printf 'aaaa\trefs/heads/ship\n' >"$NOTES_FIXTURE/heads.of.pub"
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:me/.dotfiles-private#42, left open for the final landing'
  # a repo that is no dotfiles half asks the pair nothing
  rm "$NOTES_FIXTURE/heads.of.pub"
  : >"$LOG"
  echo git@github.com:o/r.git >"$NOTES_FIXTURE/origin.url"
  echo https://github.com/o/r/pull/42 >"$NOTES_FIXTURE/url"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_success
  run grep 'ls-remote --heads' "$LOG"
  assert_failure
}

@test "a dotfiles landing that cannot read its pair under the forgejo hold requeues its item behind it and exits 6, else refuses (ar-9614)" {
  # NEGATIVE CONTROL: before ar-9614 a failed pair read under the forgejo hold died "re-run", so a dispatched session kept
  # its green PR open for hours and tripped fleet-bottleneck (#5759, #5760, #5770 on 2026-12-13).
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  mkdir -p "$BATS_TEST_TMPDIR/pub" "$BATS_TEST_TMPDIR/priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  touch "$NOTES_FIXTURE/remote.fail"
  # no hold in force: the refusal says re-run, as before
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: listing the branches of '"$BATS_TEST_TMPDIR"'/pub named for ship failed, nothing touched'
  "$REPO_ROOT/.local/bin/agent-hold" set forgejo --kind resource --by ar-9017 "the private forge answers 403"
  # a hand session is told the requeue command, and the item stays as it was
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'failed while forgejo since'
  assert_output --partial 'put ship behind it (agent-queue requeue ship --hold forgejo)'
  [ -n "$(find "$AGENT_QUEUE_DIR/running" -name '*-ship.md')" ] || fail 'a hand landing moved the item'
  # the split search of both owners takes the same way while the hold is in force
  rm "$NOTES_FIXTURE/remote.fail"
  touch "$NOTES_FIXTURE/search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'the search for open PRs naming ship failed while forgejo since'
  rm "$NOTES_FIXTURE/search.fail"
  touch "$NOTES_FIXTURE/remote.fail"
  # the item's own session requeues it behind the hold, the PR in open_pr:, and exits 6
  AGENT_QUEUE_ITEM=ship run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'ship is requeued behind hold forgejo with me/.dotfiles-private#42 in open_pr:'
  assert_output --partial '(/wind-down, not auto)'
  run cat "$(find "$AGENT_QUEUE_DIR/queued" -name '*-ship.md')"
  assert_line 'tags: hold:forgejo'
  assert_line 'open_pr: me/.dotfiles-private#42'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "the pair search lists a PR found under both owners once, and skips a checkout whose origin is the other forge's mirror (ar-8414)" {
  forgejo
  echo git@github.com:mirror/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/org/.dotfiles/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5300,"repository":{"nameWithOwner":"ORG/.dotfiles"},"body":"Item: ship"},{"number":5300,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'ORG/.dotfiles#5300 is open and names ship'
  refute_output --partial '#5300 org/.dotfiles#5300'
  run grep -c 'owner=mirror' "$LOG"
  assert_output 0
}

@test "a private dotfiles landing's plan naming an open public PR in the pair's GitHub owner refuses a full landing (ar-8465)" {
  # NEGATIVE CONTROL: before ar-8465 pr_open_listed listed only the PR's own owner, so the plan gate never saw
  # org/.dotfiles#5212, named in the plan with no Item: line, and the private landing closed the item (ar-8414 review).
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"No item line."}]' >"$NOTES_FIXTURE/search.owner.org.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf '%s\n' '# ship' '' 'Waits on org/.dotfiles#5212.' '' '## Phases' '' '- [ ] land it' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "org/.dotfiles#5212 is open and named by the plan $HOME/.agent/plans/_live/ship.md"
  run grep -c '^gh search prs --owner org .*--limit 1000' "$LOG"
  assert_output 1
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "the plan gate lists a PR found under both GitHub owners once (ar-8465)" {
  forgejo
  echo git@github.com:org/.dotfiles.git >"$NOTES_FIXTURE/origin.of.pub"
  echo https://forgejo.example/me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.of.priv"
  export DOTFILES="$BATS_TEST_TMPDIR/pub" DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/priv"
  echo https://github.com/me/.dotfiles-private/pull/42 >"$NOTES_FIXTURE/url"
  echo git@github.com:me/.dotfiles-private.git >"$NOTES_FIXTURE/origin.url"
  printf '%s' '[{"number":5212,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"No item line."}]' >"$NOTES_FIXTURE/search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf 'Waits on org/.dotfiles#5212.\n' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'org/.dotfiles#5212 is open and named by the plan'
  refute_output --partial 'org/.dotfiles#5212 org/.dotfiles#5212'
}

@test "a full page of open Forgejo PRs with long bodies is read past ARG_MAX, and the PR naming the item still refuses" {
  # NEGATIVE CONTROL: before ar-7690 each page was joined by passing every body so far back to jq as
  # --argjson; 50 bodies of 3 KB passed the 128 KB argument limit, so landing .dotfiles-private#209
  # failed "Argument list too long" (2026-12-05).
  forgejo
  jq -nc '[range(49) | {number: (. + 100), repository: {full_name: "o/p"}, body: ("x" * 3000)}] + [{number: 7, repository: {full_name: "o/p"}, body: ("x" * 3000 + "\nItem: ship")}]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  refute_output --partial 'Argument list too long'
  assert_output --partial 'o/p#7 is open and names ship'
  run grep -c '^curl GET issues/search?type=pulls&state=open&owner=o&limit=50&page=2$' "$LOG"
  assert_output 1
}

@test "an open Forgejo PR the item's plan names, with no Item: line, refuses a full landing; --partial lands" {
  # NEGATIVE CONTROL: before ar-7466 the split search read only Item: lines, so public #3979 closed hc-730
  # while Forgejo .dotfiles-private#1, named in its plan with no Item: line, was still open (2026-11-30).
  forgejo
  printf '%s' '[{"number":1,"repository":{"full_name":"o/.p"},"body":"The flip."}]' >"$NOTES_FIXTURE/fj.search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  printf '%s\n' '# ship' '' '- Blocked on the label for Forgejo `.P#1` (ask x).' '' '## Phases' '' '- [ ] land it' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial "o/.p#1 is open and named by the plan $HOME/.agent/plans/_live/ship.md, so ship's work is not all landed, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/.p#1 with the full flags (agent-land 1 --repo o/.p --item ship)"
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line 'item: ship partial with pr:o/r#42, left open for the final landing'
  # Once that PR is no longer open, the final landing closes the item.
  echo '[]' >"$NOTES_FIXTURE/fj.search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial 'item: ship done with pr:o/r#42'
}

@test "the plan gate passes an open PR it names whose Item: line names another item: that is the other item's work" {
  mkdir -p "$HOME/.agent/plans/_live"
  printf 'Waits on o/p#43.\n' >"$HOME/.agent/plans/_live/ship.md"
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"Item: other"}]' >"$NOTES_FIXTURE/search.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "the plan gate reads repo-named refs and URLs, never a bare #N, another owner or this PR itself" {
  printf '%s' '[{"number":43,"repository":{"nameWithOwner":"o/p"},"body":"No item line."},{"number":42,"repository":{"nameWithOwner":"o/r"},"body":"Item: ship"}]' >"$NOTES_FIXTURE/search.json"
  mkdir -p "$HOME/.agent/plans/_live"
  for ref in 'p #43' 'o/p#43' 'https://github.com/o/p/pull/43'; do
    printf 'Waits on %s.\n' "$ref" >"$HOME/.agent/plans/_live/ship.md"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'o/p#43 is open and named by the plan'
  done
  printf '%s\n' 'Landed as #43, and o/r#42 is this one; x/p#43 is elsewhere.' '- [x] earlier (#43)' >"$HOME/.agent/plans/_live/ship.md"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
}

@test "a GitHub owner with no Forgejo user has no Forgejo PRs, so the split search passes it" {
  # NEGATIVE CONTROL: before ar-7359 the owner was read from the search's 400, which a token without
  # read:issue never reached (a 403 for every owner), so every landing of that org was refused.
  forgejo
  touch "$NOTES_FIXTURE/fj.user.none" "$NOTES_FIXTURE/fj.search.bad400"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#42'
  run grep -c '^curl GET users/o$' "$LOG"
  assert_output 1
  run grep -c 'issues/search' "$LOG"
  assert_output 0
}

@test "an owner lookup that gets no answer goes on to the search, which still refuses a failure" {
  forgejo
  touch "$NOTES_FIXTURE/fj.user.down" "$NOTES_FIXTURE/fj.search.bad400"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: Forgejo issues/search on forgejo.example: '
}

@test "an owner lookup that is not Forgejo's own 'does not exist' goes on to the search, which still refuses a failure" {
  forgejo
  touch "$NOTES_FIXTURE/fj.search.bad400"
  for f in fj.user.proxy404 fj.user.403 ''; do
    [ -z "$f" ] || touch "$NOTES_FIXTURE/$f"
    : >"$LOG"
    run "$LAND" 42 --item ship
    assert_failure 2
    assert_output --partial 'split: the search for open PRs naming ship failed'
    run grep -c 'issues/search' "$LOG"
    assert_output 1
    [ -z "$f" ] || rm "$NOTES_FIXTURE/$f"
  done
}

@test "a failed split search refuses the full landing with nothing touched" {
  touch "$NOTES_FIXTURE/search.fail"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'split: the search for open PRs naming ship failed, nothing touched: gh: API rate limit exceeded (HTTP 403); re-run'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "an item whose pr: lists two open PRs lands one --partial, then the other closes it with both merges" {
  # NEGATIVE CONTROL: before ar-1267 the --partial landing refused "o/p#43, which is OPEN: land it first
  # (... --partial)", and so did the other, so neither could land (ar-314, 2026-11-09).
  agent-queue set ship 'pr=o/r#42 o/p#43' >/dev/null
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_line --partial 'item: ship partial with pr:o/r#42'
  assert_line --partial '; merged: waits for o/p#43, still open, left open for the final landing'
  # merged: cannot list #42 beside an open #43 and stay in step, so it waits empty for the final landing.
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, (.merged // "")] | join("|")' <<<"$output")" 'running|yes|o/r#42 o/p#43|'
  [ -z "$(board_calls)" ] || fail 'partial landing closed the row'
  # A re-run of the partial landing (now MERGED) leaves the same record.
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, (.merged // "")] | join("|")' <<<"$output")" 'running|yes|o/r#42 o/p#43|'
  # The final landing reads #42's merge from gh and records both, in step.
  echo '{"state":"MERGED","mergeCommit":{"oid":"abcdef0123456789abcdef0123456789abcdef01"}}' >"$NOTES_FIXTURE/prior.json"
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'landed #43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.partial // ""), .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/p#43|abcdef0123456789abcdef0123456789abcdef01 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/p#43'
  run board_calls
  assert_output --partial 'done ship it --proof pr:o/p#43'
}

@test "a partial landed, then handed off --await on the final PR, lands that PR with both merges in step (ar-9229)" {
  # NEGATIVE CONTROL: before ar-9229 the handoff added o/p#43 to pr: beside #42's merged: sha, so the lists
  # read two refs and one merge and the final landing died "out of step" in settle_prior (ar-9096's #5683).
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.partial, .pr, .merged] | join("|")' <<<"$output")" 'yes|o/r#42|fedcba9876543210fedcba9876543210fedcba98'
  echo 'final landing waits on its checks' >"$HOME/handoff-note.md"
  MERGE_PROOF_BRANCH=main run agent-queue handoff ship --note "$HOME/handoff-note.md" --dir "$SANDBOX" --await o/p#43
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .awaiting, .pr, (.merged // "")] | join("|")' <<<"$output")" 'review|yes|o/p#43|o/r#42 o/p#43|'
  # The lander dispatch starts for the green PR: the final landing reads #42's merge from gh and records both.
  echo '{"state":"MERGED","mergeCommit":{"oid":"fedcba9876543210fedcba9876543210fedcba98"}}' >"$NOTES_FIXTURE/prior.json"
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  refute_output --partial 'out of step'
  assert_line 'landed #43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, (.partial // ""), .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/p#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/p#43'
}

@test "an earlier PR closed unmerged, or lists out of step, refuse before the merge with the way out" {
  agent-queue set ship pr=o/p#1794 >/dev/null
  echo '{"state":"CLOSED","mergeCommit":null}' >"$NOTES_FIXTURE/prior.json"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'queue item ship records o/p#1794, closed unmerged or not found: drop it from'
  agent-queue set ship 'pr=o/p#1794 o/q#7' merged=abcdef0123456789abcdef0123456789abcdef01 >/dev/null
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'out of step'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
}

@test "partial protects an already merged PR and refuses a finished item or plan phase" {
  echo MERGED >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship --partial
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '.state + " " + .partial' <<<"$output")" 'running yes'
  run "$LAND" 42 --item ship --partial --plan "$PLAN" --phase '6. agent-land'
  assert_failure 2
  run "$LAND" 42 --item ship
  assert_success
  run "$LAND" 42 --item ship --partial
  assert_failure 2
  assert_output --partial 'already done'
}

@test "partial dry run describes keeping the item and row open" {
  run "$LAND" 42 --item ship --partial --dry-run
  assert_success
  assert_output --partial 'partial=yes once #42 is merged'
  assert_output --partial 'board: left open until the final landing'
  refute_output --partial 'move ship done'
  refute_output --partial 'board: notes'
  refute_output --partial 'split:'
}

@test "the final second PR retries a failed board step after a partial first landing" {
  run "$LAND" 42 --item ship --partial
  assert_success
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/p/pull/43 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  cp "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-working"
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/notes"
  run "$LAND" 43 --item ship
  assert_failure 1
  assert_output --partial 'board failed:'
  run agent-queue show ship --json
  assert_equal "$(jq -r '.state + " " + .closing_pr' <<<"$output")" 'done o/p#43'
  cp "$SANDBOX/bin/notes-working" "$SANDBOX/bin/notes"
  run "$LAND" 43 --item ship
  assert_success
  assert_output --partial 'board: closed "ship it" with pr:o/p#43'
}

@test "a brief with two PRs in one repo lands both on its one item: the first --partial, the second closes it" {
  # NEGATIVE CONTROL: before ar-2044 the second PR was refused as "an item carries one PR per repo",
  # so release-windows-only filed ucp-1987 for #2397 (2026-11-12).
  run "$LAND" 42 --item ship --partial
  assert_success
  echo OPEN >"$NOTES_FIXTURE/state"
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa >"$NOTES_FIXTURE/merge.oid"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'landed #43'
  assert_output --partial 'board: closed "ship it" with pr:o/r#43'
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .partial, .pr, .merged, .closing_pr] | join("|")' <<<"$output")" \
    'done||o/r#42 o/r#43|fedcba9876543210fedcba9876543210fedcba98 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa|o/r#43'
  # Once done, the rule holds again: a third PR in o/r is a second task.
  echo https://github.com/o/r/pull/44 >"$NOTES_FIXTURE/url"
  run "$LAND" 44 --item ship
  assert_failure 2
  assert_output --partial 'an item carries one PR per repo'
}

@test "an open item not marked partial still refuses a second PR in a repo it carries" {
  agent-queue set ship pr=o/r#42 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  run "$LAND" 43 --item ship
  assert_failure 2
  assert_output --partial 'an item carries one PR per repo'
  assert_output --partial 'queue item ship is open and already carries o/r#42'
  assert_output --partial 'agent-queue set ship partial=yes and re-run'
  run grep -e '^gh pr merge' -e '^gh pr edit' "$LOG"
  assert_failure
  # The way out the refusal names lands it beside #42 and closes the item.
  agent-queue set ship partial=yes >/dev/null
  run "$LAND" 43 --item ship
  assert_success
  run agent-queue show ship --json
  assert_equal "$(jq -r '[.state, .pr] | join("|")' <<<"$output")" 'done|o/r#42 o/r#43'
}

@test "--dry-run refuses a second PR in one repo on an open or done item like the real run" {
  AQ_PR_PROVEN=1 agent-queue set ship pr=o/r#42 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship is open and already carries o/r#42, and an item carries one PR per repo'
  assert_output --partial 'agent-queue set ship partial=yes and re-run'
  run grep -c '^gh ' "$LOG"
  assert_output 0

  # --partial, partial=yes, or another repo (--repo o/p) passes --dry-run.
  run "$LAND" 43 --item ship --partial --dry-run
  assert_success
  run "$LAND" 43 --item ship --repo o/p --dry-run
  assert_success
  agent-queue set ship partial=yes >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_success
  agent-queue set ship partial= >/dev/null

  # A done item also refuses a second PR in the same repo on --dry-run.
  agent-queue move ship done --status ok >/dev/null
  run "$LAND" 43 --item ship --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship is done and already carries o/r#42, and an item carries one PR per repo'
}
