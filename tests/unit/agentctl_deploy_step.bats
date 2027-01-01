#!/usr/bin/env bats
# agentctl-deploy-step (ar-10195): one After deploy: command step agent-land filed as a job item runs in its repo's
# checkout on the tools host once that checkout holds the merge, and reads WORKED or FAILED from the step's exit code;
# an after-merge one (ar-10524) fast-forwards the checkout to its upstream and runs its Command: checked first.
# The tools host is this machine (the sandbox's fleet-lease stub holds every lease), the item is an agent-queue stub,
# and the checkout is a throwaway git repo that the project map gives both repos.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  STEP_BIN="$REPO_ROOT/.local/bin/agentctl-deploy-step"
  export AGENTCTL_INBOX="$SANDBOX/inbox" CHECKOUT="$SANDBOX/checkout" FLEET_HOST=state
  git init -q "$CHECKOUT"
  git -C "$CHECKOUT" -c user.name=t -c user.email=t@t commit -q --allow-empty -m one
  MERGE=$(git -C "$CHECKOUT" rev-parse HEAD)
  # The project map: dotfiles (o/.dotfiles) and r (o/r) are both the one checkout.
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  jq -n --arg c "$CHECKOUT" '{paths: {($c): "dotfiles"}, trackers: {r: {repo: "dotfiles"}}}' > "$PROJECT_MAP_FILE"
  # agent-queue show <slug> --json -> the item whose task $SANDBOX/task holds; no file, no item.
  cat > "$SANDBOX/bin/agent-queue" <<'EOF'
#!/usr/bin/env bash
[ "$1" = show ] && [ -e "$SANDBOX/task" ] || exit 1
jq -n --rawfile t "$SANDBOX/task" '{task: $t}'
EOF
  chmod +x "$SANDBOX/bin/agent-queue"
  # dotfiles-autopull --passes: 3. --now <dir>: logs its call, fetches when <dir> has a remote, and fast-forwards
  # <dir> to $SANDBOX/pull.to when that is set, except in the first $SANDBOX/holds passes (a cut build held it).
  # --gh-held: the epoch in $SANDBOX/gh.until, when a test set one.
  cat > "$SANDBOX/bin/dotfiles-autopull" <<'EOF'
#!/usr/bin/env bash
[ "$1" = --passes ] && { echo 3; exit 0; }
[ "$1" = --gh-held ] && { cat "$SANDBOX/gh.until" 2>/dev/null; exit 0; }
echo "$*" >> "$SANDBOX/pulls"
[ -z "$(git -C "$2" remote)" ] || git -C "$2" fetch -q
[ "$(wc -l < "$SANDBOX/pulls")" -gt "$(cat "$SANDBOX/holds" 2>/dev/null || echo 0)" ] || exit 0
[ ! -e "$SANDBOX/pull.to" ] || git -C "$2" merge -q --ff-only "$(cat "$SANDBOX/pull.to")"
EOF
  chmod +x "$SANDBOX/bin/dotfiles-autopull"
  export SANDBOX
}

# side_commit: a commit on a side branch of the checkout, which stays on its first branch; prints its sha.
side_commit() {
  git -C "$CHECKOUT" checkout -q -b side
  git -C "$CHECKOUT" -c user.name=t -c user.email=t@t commit -q --allow-empty -m two
  git -C "$CHECKOUT" rev-parse HEAD
  git -C "$CHECKOUT" checkout -q -
}

# task <step> [sha] [repo]: the item agent-land files for a step of <repo>#42 (default o/.dotfiles, a stowed repo)
# merged at <sha> (default the checkout's HEAD).
task() { printf 'Run the step.\n%s#42 (merge %s) left this step for once its change is live: %s\n' "${3:-o/.dotfiles}" "${2:-$MERGE}" "$1" > "$SANDBOX/task"; }

@test "a step that exits 0 in the checkout holding the merge is WORKED, run in that checkout and logged" {
  task 'pwd > ran.txt && echo step-said-hi'
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert_output --partial 'step-said-hi'
  assert_output --partial 'deploy-step: WORKED: pwd > ran.txt'
  assert_equal "$(cat "$CHECKOUT/ran.txt")" "$CHECKOUT"
  run grep -cx step-said-hi "$AGENTCTL_INBOX/after-deploy-42-x.log"
  assert_output 1
}

@test "a step that exits non-zero is FAILED with its exit code and its output" {
  task 'echo boom; exit 3'
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'boom'
  assert_output --partial 'deploy-step: FAILED: exit 3 on state: echo boom; exit 3'
}

@test "a step's GitHub reads wait out a rate limit: GH_APP_WAIT_UNTIL is an hour from the run" {
  # an App back-off of minutes failed #7754's watch-companion-loop resolve into a session (2026-12-30)
  task 'echo "wait=$GH_APP_WAIT_UNTIL"'
  before=$(date +%s)
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  wait=$(grep -m1 -oE '^wait=[0-9]+$' <<<"$output" | cut -d= -f2)
  assert [ -n "$wait" ]
  assert [ "$wait" -ge $((before + 3600)) ]
  assert [ "$wait" -le $(($(date +%s) + 3600)) ]
}

@test "a checkout that does not hold the merge runs nothing and is FAILED as not live" {
  task 'touch ran.txt' "$(side_commit)"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: the change is not live on state'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
  # it pulled once: no upstream holds the merge, so no pass could move the checkout to it
  assert_equal "$(cat "$SANDBOX/pulls")" "--now $CHECKOUT"
}

@test "a checkout behind the merge is pulled once, then the step runs" {
  ahead=$(side_commit)
  echo "$ahead" > "$SANDBOX/pull.to"
  task 'touch ran.txt' "$ahead"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ -e "$CHECKOUT/ran.txt" ]
  assert_equal "$(cat "$SANDBOX/pulls")" "--now $CHECKOUT"
  # NEGATIVE CONTROL: a checkout already holding the merge is not pulled
  rm "$SANDBOX/pulls" "$CHECKOUT/ran.txt"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ ! -e "$SANDBOX/pulls" ]
}

# ar-12450: #7619's step ran one pass and failed while a cut pre-merge build held ~/.dotfiles behind the merge.
@test "a stowed checkout a cut build holds behind the merge runs pass after pass until it moves, then the step runs" {
  tip=$(upstream)
  echo "$tip" > "$SANDBOX/pull.to"
  echo 2 > "$SANDBOX/holds"
  task 'touch ran.txt' "$tip"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ -e "$CHECKOUT/ran.txt" ]
  assert_equal "$(wc -l < "$SANDBOX/pulls")" 3
  assert_output --partial "short of merge $tip its upstream holds, after pass 1 of 3: running the next"
  assert_output --partial "after pass 2 of 3: running the next"
  run grep -c 'running the next' "$AGENTCTL_INBOX/after-deploy-42-x.log"
  assert_output 2
  # NEGATIVE CONTROL: held past --passes, the checkout is not live, nothing runs, and it stops at the count
  rm "$SANDBOX/pulls" "$CHECKOUT/ran.txt"
  git -C "$CHECKOUT" reset -q --hard "$MERGE"
  echo 5 > "$SANDBOX/holds"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: the change is not live on state'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
  assert_equal "$(wc -l < "$SANDBOX/pulls")" 3
}

# #8215's step ran its 5 passes in 7 minutes of one rate limit that autopull had the end of, and failed into a session.
@test "a stowed checkout GitHub's rate limit holds behind the merge waits for the limit's end, and that pass is not counted" {
  tip=$(upstream)
  echo "$tip" > "$SANDBOX/pull.to"
  # the limit's pass and two cut builds' after it: one pass more than --passes, were the limit's counted
  echo 3 > "$SANDBOX/holds"
  echo $(($(date +%s) + 1200)) > "$SANDBOX/gh.until"
  # sleep: logs its seconds, and the limit has ended
  printf '#!/usr/bin/env bash\necho "$1" >> "$SANDBOX/sleeps"\nrm -f "$SANDBOX/gh.until"\n' > "$SANDBOX/bin/sleep"
  chmod +x "$SANDBOX/bin/sleep"
  task 'touch ran.txt' "$tip"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ -e "$CHECKOUT/ran.txt" ]
  assert_output --partial "held by GitHub's rate limit until "
  assert_equal "$(wc -l < "$SANDBOX/pulls")" 4
  assert_equal "$(wc -l < "$SANDBOX/sleeps")" 1
  assert [ "$(cat "$SANDBOX/sleeps")" -gt 1000 ]
  assert [ "$(cat "$SANDBOX/sleeps")" -le 1200 ]
  # NEGATIVE CONTROL: a limit that ends past the hour is not waited for, and no further pass runs
  rm "$SANDBOX/pulls" "$SANDBOX/sleeps" "$CHECKOUT/ran.txt"
  git -C "$CHECKOUT" reset -q --hard "$MERGE"
  echo $(($(date +%s) + 7200)) > "$SANDBOX/gh.until"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'past the time this step waits to'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
  assert [ ! -e "$SANDBOX/sleeps" ]
  assert_equal "$(wc -l < "$SANDBOX/pulls")" 1
}

# ar-10657: a command step of a repo that is not stowed was a session, home-config's and platform's included.
@test "an After deploy: step of a repo that is not stowed fast-forwards a checkout behind the merge, never dotfiles-autopull" {
  tip=$(upstream)
  task 'touch ran.txt' "$tip" o/r
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ -e "$CHECKOUT/ran.txt" ]
  assert_equal "$(git -C "$CHECKOUT" rev-parse HEAD)" "$tip"
  assert [ ! -e "$SANDBOX/pulls" ]
  # NEGATIVE CONTROL: a merge the upstream never got is not live, and nothing runs
  rm "$CHECKOUT/ran.txt"
  task 'touch ran.txt' "$(side_commit)" o/r
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: the change is not live on state'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
}

@test "no slug, no item, no step line or no tools lease holder is FAILED before anything runs" {
  run "$STEP_BIN"
  assert_failure 1
  assert_output --partial 'FAILED: no item slug given'
  run "$STEP_BIN" no-such-item
  assert_failure 1
  assert_output --partial 'FAILED: queue item no-such-item has no task'
  printf 'just prose, no step line\n' > "$SANDBOX/task"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'names no After deploy: or after-merge step'
  task 'touch ran.txt'
  FLEET_LEASE_TOOLS_HOLDER=none run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: no tools lease holder is known'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
}

# ar-10524: an after-merge item with a role-targets command is a job too.
# upstream: the checkout tracks a bare origin, a second clone of which pushes one commit; prints that tip's sha.
upstream() {
  git clone -q --bare "$CHECKOUT" "$SANDBOX/origin.git"
  git -C "$CHECKOUT" remote add origin "$SANDBOX/origin.git"
  git -C "$CHECKOUT" fetch -q origin
  git -C "$CHECKOUT" branch -q -u "origin/$(git -C "$CHECKOUT" symbolic-ref --short HEAD)"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/other"
  git -C "$SANDBOX/other" -c user.name=t -c user.email=t@t commit -q --allow-empty -m later
  git -C "$SANDBOX/other" push -q origin HEAD
  git -C "$SANDBOX/other" rev-parse HEAD
}
# am_task [command]: the after-merge item agent-land files for a role of o/r#42 merged at the checkout's HEAD, its
# Command: line the given one (none when empty). apply-stub logs each run's arguments and exits $SANDBOX/check.rc on
# a --check run.
am_task() {
  printf '%s\n' 'check(deploy): apply ansible role x (left by o/r#42)' '' \
    "o/r#42 (merge ${MERGE:0:12}) changed ansible/roles/x/tasks/main.yml, and r's .agent-land/after-merge leaves this step for every merge that changes ansible/roles/: apply ansible role x" \
    'Roles: x' ${1:+"Command: $1"} 'Run it at the base'"'"'s tip when you start.' > "$SANDBOX/task"
  cat > "$SANDBOX/bin/apply-stub" <<'EOS'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/applies"
case " $* " in *' --check '*) exit "$(cat "$SANDBOX/check.rc" 2>/dev/null || echo 0)" ;; esac
EOS
  chmod +x "$SANDBOX/bin/apply-stub"
}

@test "an after-merge item fast-forwards the checkout to the base's tip, runs its Command: with --check --diff, then without, and is WORKED" {
  tip=$(upstream)
  am_task 'apply-stub --limit h-x --tags x'
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_success
  assert_output --partial 'deploy-step: WORKED: apply-stub --limit h-x --tags x'
  assert_equal "$(git -C "$CHECKOUT" rev-parse HEAD)" "$tip"
  assert_equal "$(cat "$SANDBOX/applies")" "--limit h-x --tags x --check --diff
--limit h-x --tags x"
  # NEGATIVE CONTROL: dotfiles-autopull is the stowed repos' pull, never an after-merge step's
  assert [ ! -e "$SANDBOX/pulls" ]
}

@test "an after-merge check run that exits non-zero is FAILED and applies nothing" {
  upstream >/dev/null
  am_task 'apply-stub --limit h-x'
  echo 2 > "$SANDBOX/check.rc"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: the check run exited 2 on state, so nothing was applied: apply-stub --limit h-x --check --diff'
  assert_equal "$(cat "$SANDBOX/applies")" "--limit h-x --check --diff"
}

# ar-12110 (hc-2423): one unreachable host made the check run exit 4, and nothing was applied to the other 20.
# recap_stub <recap lines>: apply-stub prints a PLAY RECAP of those lines on its --check run and exits $SANDBOX/check.rc.
recap_stub() {
  { echo 'PLAY RECAP *********************************************************************'; printf '%s\n' "$@"; } > "$SANDBOX/recap"
  cat > "$SANDBOX/bin/apply-stub" <<'EOS'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/applies"
case " $* " in *' --check '*) cat "$SANDBOX/recap"; exit "$(cat "$SANDBOX/check.rc" 2>/dev/null || echo 0)" ;; esac
EOS
}

@test "a check run that exits 4 for one unreachable host applies the hosts that passed and is FAILED naming only the unreachable one (ar-12110)" {
  upstream >/dev/null
  am_task 'apply-stub --tags x'
  recap_stub 'h-a                        : ok=12   changed=2    unreachable=0    failed=0    skipped=3    rescued=0    ignored=0' \
    'h-b                        : ok=0    changed=0    unreachable=1    failed=0    skipped=0    rescued=0    ignored=0' \
    $'\e[0;32mh-c\e[0m                        : \e[0;32mok=4\e[0m    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0'
  echo 4 > "$SANDBOX/check.rc"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_equal "$(cat "$SANDBOX/applies")" "--tags x --check --diff
--tags x --limit h-a,h-c"
  assert_output --partial 'deploy-step: FAILED: 1 host(s) not clean in the check run (exit 4) on state, so apply-stub --tags x --limit h-a,h-c was applied; a session applies them: apply-stub --tags x --limit h-b (recap: h-b changed=0 failed=0 unreachable=1; output: '
  refute_output --partial 'h-a changed'
  refute_output --partial 'h-c changed'
}

@test "a partial check run whose apply on the passing hosts fails is FAILED on that apply (ar-12110)" {
  upstream >/dev/null
  am_task 'apply-stub --tags x'
  recap_stub 'h-a                        : ok=1    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0' \
    'h-b                        : ok=1    changed=0    unreachable=0    failed=1    skipped=0    rescued=0    ignored=0'
  echo 2 > "$SANDBOX/check.rc"
  printf 'exit 3\n' >> "$SANDBOX/bin/apply-stub"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: exit 3 on state: apply-stub --tags x --limit h-a (output: '
}

@test "a check run that fails every host, or exits other than 2 or 4, applies nothing (ar-12110)" {
  upstream >/dev/null
  am_task 'apply-stub --tags x'
  recap_stub 'h-a                        : ok=0    changed=0    unreachable=1    failed=0    skipped=0    rescued=0    ignored=0'
  echo 4 > "$SANDBOX/check.rc"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: the check run exited 4 on state, so nothing was applied: apply-stub --tags x --check --diff'
  assert_equal "$(cat "$SANDBOX/applies")" "--tags x --check --diff"
  # NEGATIVE CONTROL: exit 8, a play broken off, does not trust a recap with a passing host
  rm "$SANDBOX/applies"
  recap_stub 'h-a                        : ok=1    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0' \
    'h-b                        : ok=1    changed=0    unreachable=0    failed=1    skipped=0    rescued=0    ignored=0'
  echo 8 > "$SANDBOX/check.rc"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: the check run exited 8 on state, so nothing was applied'
  assert_equal "$(cat "$SANDBOX/applies")" "--tags x --check --diff"
}

# ar-12082: an ansible --check --diff prints a templated secret, and step_fail points sessions at both files it went to.
@test "a check run's diff body reaches neither the inbox log nor stdout, the runner's stdout.log; its headers and other lines do" {
  upstream >/dev/null
  am_task 'apply-stub --limit h-x'
  cat > "$SANDBOX/bin/apply-stub" <<'EOS'
#!/usr/bin/env bash
out=$'TASK [x : env file] ***\n--- before: /etc/app/env\n+++ after: /etc/app/env\n@@ -1,2 +1,2 @@\n DB_PASS=context-s3cret\n-API_KEY=old-s3cret\n\e[0;32m+API_KEY=new-s3cret\e[0m\nfatal: [h-x]: FAILED! => check-said-no'
  printf '%s\n' "$out" | tee "$SANDBOX/raw"
  exit 2
EOS
  chmod +x "$SANDBOX/bin/apply-stub"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: the check run exited 2 on state, so nothing was applied'
  log="$AGENTCTL_INBOX/after-merge-abc-42-x-r.log"
  stdout=$output
  for secret in context-s3cret old-s3cret new-s3cret; do
    [[ "$stdout" != *"$secret"* ]] || fail "$secret reached stdout: $stdout"
    run grep -c "$secret" "$log"
    assert_output 0
  done
  run cat "$log"
  assert_output --partial $'--- before: /etc/app/env\n+++ after: /etc/app/env\n@@ -1,2 +1,2 @@\n[3 diff lines dropped'
  assert_output --partial 'fatal: [h-x]: FAILED! => check-said-no'
  # NEGATIVE CONTROL: the run did print every secret, so the filter, not a quiet stub, kept them out
  assert_equal "$(grep -c s3cret "$SANDBOX/raw")" 3
}

# ar-10657: home-config's mon-hel1 and helm steps had no Command: line, so each merge to apps/monitoring/ held a session.
@test "an after-merge item with no Command: line runs its step once as written, at the base's tip (ar-10657)" {
  tip=$(upstream)
  am_task ''
  sed -i 's/: apply ansible role x$/: apply-stub --limit h-x --check --diff \&\& apply-stub --limit h-x/' "$SANDBOX/task"
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_success
  assert_output --partial 'deploy-step: WORKED: apply-stub --limit h-x --check --diff && apply-stub --limit h-x'
  assert_equal "$(git -C "$CHECKOUT" rev-parse HEAD)" "$tip"
  # NEGATIVE CONTROL: no --check --diff is appended to a step that carries its own check
  assert_equal "$(cat "$SANDBOX/applies")" "--limit h-x --check --diff
--limit h-x"
}

# ar-10942: release-state's `git fetch forgejo master` in the same checkout every 15 minutes wrote its own for-merge line
# into FETCH_HEAD while the step's fetch ran, and `git pull --ff-only` read two heads: "Cannot fast-forward to multiple
# branches". The hook plays that second fetcher: it appends one more for-merge line while the step's fetch updates refs.
@test "an after-merge fast-forward holds while another fetch in the checkout writes FETCH_HEAD (ar-10942)" {
  tip=$(upstream)
  cat > "$CHECKOUT/.git/hooks/reference-transaction" <<'EOS'
#!/usr/bin/env bash
[ "$1" = committed ] || exit 0
grep -q ' refs/remotes/' || exit 0
printf '%s\t\tbranch '"'"'other'"'"' of elsewhere\n' "$(git rev-parse HEAD)" >> "$(git rev-parse --git-dir)/FETCH_HEAD"
EOS
  chmod +x "$CHECKOUT/.git/hooks/reference-transaction"
  am_task 'apply-stub --limit h-x'
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_success
  assert_output --partial 'deploy-step: WORKED: apply-stub --limit h-x'
  assert_equal "$(git -C "$CHECKOUT" rev-parse HEAD)" "$tip"
  # NEGATIVE CONTROL: the hook did write a second for-merge line, the one `git pull` refused on
  assert_equal "$(grep -vc not-for-merge "$CHECKOUT/.git/FETCH_HEAD")" 2
}

@test "an after-merge checkout that does not fast-forward is FAILED before anything runs" {
  # no upstream to fast-forward to
  am_task 'apply-stub --limit h-x'
  run "$STEP_BIN" after-merge-abc-42-x-r
  assert_failure 1
  assert_output --partial "FAILED: the change is not live on state: "
  assert_output --partial "$CHECKOUT does not fast-forward to its upstream"
  assert [ ! -e "$SANDBOX/applies" ]
}

# ar-10930: an inventory, group_vars or playbook change is the all item, which held a session per merge; as a job it
# only checks every host, and a session is filed only for the hosts its PLAY RECAP shows are not clean.
# all_task <recap lines>: the all item, its apply-stub printing a PLAY RECAP of those lines on the check run.
all_task() {
  am_task 'apply-stub site'
  sed -i 's/^Roles: x$/Roles: all/' "$SANDBOX/task"
  { echo 'PLAY RECAP *********************************************************************'; printf '%s\n' "$@"; } > "$SANDBOX/recap"
  cat > "$SANDBOX/bin/apply-stub" <<'EOS'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/applies"
echo 'PLAY [an earlier play] *****'
cat "$SANDBOX/recap"
exit "$(cat "$SANDBOX/check.rc" 2>/dev/null || echo 0)"
EOS
}

@test "the all item runs only its check, and with every recap host clean is WORKED with nothing applied (ar-10930)" {
  upstream >/dev/null
  all_task 'h-a                        : ok=12   changed=0    unreachable=0    failed=0    skipped=3    rescued=0    ignored=0' \
    $'\e[0;32mh-b\e[0m                        : \e[0;32mok=4\e[0m    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0'
  run "$STEP_BIN" after-merge-abc-42-r
  assert_success
  assert_output --partial 'deploy-step: WORKED: check only, every host clean: apply-stub site --check --diff'
  # NEGATIVE CONTROL: the apply itself never runs, not even on clean hosts
  assert_equal "$(cat "$SANDBOX/applies")" "site --check --diff"
}

@test "the all item with hosts the check would change or could not reach is FAILED naming them as an --limit list, nothing applied (ar-10930)" {
  upstream >/dev/null
  echo 4 > "$SANDBOX/check.rc"
  all_task 'h-a                        : ok=12   changed=2    unreachable=0    failed=0    skipped=3    rescued=0    ignored=0' \
    'h-b                        : ok=4    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0' \
    'h-c                        : ok=0    changed=0    unreachable=1    failed=0    skipped=0    rescued=0    ignored=0' \
    'h-d                        : ok=9    changed=1    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0'
  run "$STEP_BIN" after-merge-abc-42-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: 3 host(s) not clean in the check run (exit 4) on state, so nothing was applied; a session applies them: apply-stub site --limit h-a,h-c,h-d (recap: h-a changed=2 failed=0 unreachable=0; h-c changed=0 failed=0 unreachable=1; h-d changed=1 failed=0 unreachable=0;'
  refute_output --partial 'h-b changed'
  assert_equal "$(cat "$SANDBOX/applies")" "site --check --diff"
}

@test "the all item whose check prints no PLAY RECAP is FAILED as no host read (ar-10930)" {
  upstream >/dev/null
  all_task
  : > "$SANDBOX/recap"
  echo 1 > "$SANDBOX/check.rc"
  run "$STEP_BIN" after-merge-abc-42-r
  assert_failure 1
  assert_output --partial 'deploy-step: FAILED: the check run exited 1 on state and printed no PLAY RECAP, so no host was read: apply-stub site --check --diff'
  # NEGATIVE CONTROL: a clean recap with a non-zero exit is not WORKED either
  all_task 'h-a                        : ok=1    changed=0    unreachable=0    failed=0    skipped=0    rescued=0    ignored=0'
  run "$STEP_BIN" after-merge-abc-42-r
  assert_failure 1
  assert_output --partial 'though every recap host is clean'
}
