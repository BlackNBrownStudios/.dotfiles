#!/usr/bin/env bats
# agent-land --outage (lib/outage.sh): the human's break-glass merge in a GitHub Actions incident. It is refused
# without an open incident, from a session the human did not open, past a ruleset the caller cannot bypass, on a
# head with checks or pushed under OUTAGE_QUIET ago, and on a whole-tier or rust/notes/ui pick; else it runs the
# pick on a fleet worker over ssh, merges with --admin, writes the Outage-land line and queues tests.yml on main.
# gh, git, provider-status, ssh and the pick are stubbed (common.bash, outage_on); outage_script runs on real git.
# shard-seconds: 14

load 'common'

INCIDENT='[{"name":"GitHub","state":"incident","incidents":[{"name":"Actions delayed","impact":"major","url":null,"components":["Actions","Webhooks"]}]}]'

# outage_on: a human's session in an Actions incident, on a head origin/pr-42 got two hours ago with no
# checks, a base whose ruleset 7 requires checks, a unit pick of two files and one worker, w1, whose docker
# answers and whose run goes green with 3 tests. Fixtures (in $NOTES_FIXTURE):
#   ruleset.can  the ruleset's current_user_can_bypass (always)
#   reflog       what git reflog prints for the head branch (HEAD's sha, two hours ago)
#   pick.<tier>  the files tests/pick.sh picks for <tier> (none), pick.<tier>.err its stderr
#   docker.rc    the probe's exit on every worker (0), probe.<ip> on the worker at <ip> (docker answers and it
#                has a checkout); run.out, run.rc: the worker run's output and exit
#   base.seq     what git rev-parse origin/main prints, one line a call (the stub's 0123456789abcdef after)
outage_on() {
  # the human runs agent-land, so the derivation reads tool agent-land, and its agent-queue add is caller_land
  export AGENT_CALLER_FAKE='{"kind":"human","tool":"agent-land"}'
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.json"
  printf '[{"type":"required_status_checks","ruleset_id":7,"parameters":{}}]\n' >"$NOTES_FIXTURE/rules.json"
  printf '0123456789abcdef refs/remotes/origin/pr-42@{%s}\n' "$(($(date +%s) - 7200))" >"$NOTES_FIXTURE/reflog"
  printf 'unit/a.bats\nunit/b.bats\n' >"$NOTES_FIXTURE/pick.unit"
  printf 'outage-run: 3 tests\n' >"$NOTES_FIXTURE/run.out"
  mv "$SANDBOX/bin/gh" "$SANDBOX/bin/gh.real"
  cat >"$SANDBOX/bin/gh" <<'EOF'
#!/usr/bin/env bash
case "$*" in 'api repos/o/r/rulesets/'*)
  printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  cat "$NOTES_FIXTURE/ruleset.can" 2>/dev/null || echo always; exit 0 ;; esac
exec "$0.real" "$@"
EOF
  mv "$SANDBOX/bin/git" "$SANDBOX/bin/git.real"
  cat >"$SANDBOX/bin/git" <<'EOF'
#!/usr/bin/env bash
q="$NOTES_FIXTURE/base.seq"
if [ "$*" = 'rev-parse origin/main' ] && [ -s "$q" ]; then
  printf 'git %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; head -1 "$q"; sed -i 1d "$q"; exit 0
fi
[ "$1" = reflog ] || exec "$0.real" "$@"
printf 'git %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/reflog" 2>/dev/null || true
EOF
  cat >"$SANDBOX/bin/pick" <<'EOF'
#!/usr/bin/env bash
printf 'pick %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/pick.$1.err" >&2 2>/dev/null || true
cat "$NOTES_FIXTURE/pick.$1" 2>/dev/null || true
EOF
  cat >"$SANDBOX/bin/ssh" <<'EOF'
#!/usr/bin/env bash
# one line a call: the run's script text spans many
printf 'ssh %s\n' "$(tr '\n' ' ' <<<"$*")" >>"$NOTES_FIXTURE/calls.log"
case "$*" in
*"'--probe'"*) h=$(grep -o '192\.0\.2\.[0-9]*' <<<"$*" | head -1)
  exit "$(cat "$NOTES_FIXTURE/probe.$h" 2>/dev/null || cat "$NOTES_FIXTURE/docker.rc" 2>/dev/null || echo 0)" ;;
*"'outage-run'"*) cat "$NOTES_FIXTURE/run.out"; exit "$(cat "$NOTES_FIXTURE/run.rc" 2>/dev/null || echo 0)" ;;
esac
exit 255
EOF
  chmod +x "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/gh" "$SANDBOX/bin/git" "$SANDBOX/bin/pick" "$SANDBOX/bin/ssh"
  export AGENT_LAND_OUTAGE_PICK="$SANDBOX/bin/pick" FLEET_HOST=state
  export FLEET_HOSTS_JSON='{"name":"ws","dest":"u@192.0.2.9","port":22,"repos":["/ws/.dotfiles"],"local":true}
{"name":"w1","dest":"u@192.0.2.40","port":22,"repos":["/w1/.dotfiles"],"local":false}'
}

land_outage() { run "$LAND" 42 --item ship --outage "$@"; }

# outage_board: dotfiles' rows go on agent-runtime's lab sheet, whose add prints row ar-90, so a held add files its row.
outage_board() {
  jq -n '{paths: {"/ws/.dotfiles": "dotfiles"}, trackers: {dotfiles: {owner: "agent-runtime"}, "agent-runtime": {code: "ar", lab: "personal", repo: "dotfiles"}}}' >"$SANDBOX/aq-map.json"
  export AGENT_QUEUE_PROJECT_MAP="$SANDBOX/aq-map.json"
  printf -- '- [ ] check(ci): run tests.yml <!-- id:ar-90 -->\n' >"$NOTES_FIXTURE/ptask.agent.added"
}

# refused <step text> [<runs>] [<step>]: the land stopped at <step> (outage) naming it, with no merge and
# <runs> worker runs so far in the case (0)
refused() {
  assert_failure 1
  assert_output --partial "agent-land: ${3:-outage} failed: $1"
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
  run grep -c "'outage-run' 'o/r'" "$LOG"
  assert_output "${2:-0}"
}

@test "--outage in an Actions incident: the pick runs on a worker, not the workstation, then it merges with --admin, writes Outage-land and files tests.yml on main as a row held to its time" {
  outage_on
  : >"$NOTES_FIXTURE/ci.shape"
  outage_board
  land_outage
  assert_success
  assert_line 'outage: GitHub: Actions delayed (major)'
  assert_line 'outage: green on w1: lint and 3 tests'
  assert_line 'landed #42'
  run grep -c 'pr merge 42 --squash --admin --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  # no checks wait, and no catch-up push before the run
  run grep -c 'pr checks 42$\|^git push' "$LOG"
  assert_output 0
  # the ruleset was read, and shape-grow ran here though a workflow names it: CI will not run it
  run grep -c '^gh api repos/o/r/rulesets/7 --jq .current_user_can_bypass$' "$LOG"
  assert_output 1
  run grep -c '^shape-grow ' "$LOG"
  assert_output 1
  # the workstation never got the run; w1 ran the script on PR 42's head and base with both picked files, in its checkout
  run grep -c '192.0.2.9' "$LOG"
  assert_output 0
  run grep "'outage-run'" "$LOG"
  assert_output --partial "u@192.0.2.40"
  assert_output --partial "'outage-run' 'o/r' '42' '0123456789abcdef' '0123456789abcdef' 'unit/a.bats unit/b.bats' '/w1/.dotfiles'"
  # each tier was asked against the merge base
  run grep -c '^pick [a-z]* 5eedbase5eedbase$' "$LOG"
  assert_output 5
  # the base was fetched before the pick and again after the run; the line went in before the merge
  run grep -c '^git -C . fetch -q origin$' "$LOG"
  assert_output 2
  [ "$(grep -n '^gh pr edit' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n '^gh pr merge' "$LOG" | cut -d: -f1)" ]
  run grep -c 'Outage-land: GitHub: Actions delayed (major), w1, 3 tests' "$NOTES_FIXTURE/body"
  assert_output 1
  # Held to a time, it cannot start now: it waits on its board row with the at: gate, not in the queue (ar-10197).
  run grep -cF 'ptask agent-runtime --owner agent add --detail=check(ci): run tests.yml on main for o/r#42' "$LOG"
  assert_output 1
  run grep -cE '#at/[0-9-]+/[0-9]+' "$LOG"
  assert_output 1
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/*-outage-ci-42-r.md 2>/dev/null)" ] || fail "the held recheck entered the queue"
  # ar-8942: a green run closed with no PR is no miss; under a ci title (exit pr) it was stamped no-pr.
  # A real add types the item from its title (notes row parse); the sandbox's notes stub parses no row, so set it.
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  kind=$(grep -m1 -oE 'add --detail=[a-z]+\([^)]*\): run tests\.yml' "$LOG"); kind=${kind#add --detail=}; kind=${kind%%(*}
  [ "$kind" = check ]
  agent-queue add --project dotfiles --slug outage-ci-42-r 'check(ci): run tests.yml on main for o/r#42' >/dev/null
  agent-queue set outage-ci-42-r "type=$kind" >/dev/null
  agent-queue move outage-ci-42-r done --status ok >/dev/null
  run agent-queue show outage-ci-42-r
  assert_line 'outcome: unrated'
  # NEGATIVE CONTROL of the mapping (the kind assert above catches a reverted title): the old ci kind closed clean is no-pr
  agent-queue add --project dotfiles --slug outage-old 'ci(main): run tests.yml on main for o/r#42' >/dev/null
  agent-queue set outage-old type=ci >/dev/null
  agent-queue move outage-old done --status ok >/dev/null
  run agent-queue show outage-old
  assert_line 'outcome: no-pr'
}

@test "--outage with no GitHub incident on Actions or Webhooks, or no status page read: refused before any worker" {
  outage_on
  rm "$NOTES_FIXTURE/provider.json"
  land_outage
  refused 'provider-status names no open GitHub incident on Actions or Webhooks'
  printf '[{"name":"GitHub","state":"incident","incidents":[{"name":"Codespaces down","impact":"major","url":null,"components":["Codespaces"]}]}]\n' >"$NOTES_FIXTURE/provider.json"
  land_outage
  refused 'provider-status names no open GitHub incident'
  echo 'not json' >"$NOTES_FIXTURE/provider.json"
  land_outage
  refused "provider-status could not read GitHub's status page"
}

@test "--outage from a session the human did not open is refused before anything is read" {
  outage_on
  export AGENT_CALLER_FAKE='{"kind":"land"}'
  land_outage
  assert_failure 2
  assert_output --partial "--outage is the human's"
  [ ! -s "$NOTES_FIXTURE/provider.calls" ]
  run grep -c '^ssh\|^gh pr merge' "$LOG"
  assert_output 0
  # nor with --verdict, a validate item's
  export AGENT_CALLER_FAKE='{"kind":"human"}'
  land_outage --verdict pass --note x
  assert_failure 2
  assert_output --partial '--outage merges past the gate'
}

@test "--outage past a ruleset this caller cannot bypass is refused naming the human's github-lock action" {
  outage_on
  echo never >"$NOTES_FIXTURE/ruleset.can"
  land_outage
  assert_output --partial "is the human's github-lock action (capabilities.md); until then agent-land 42 waits for the checks"
  refused 'ruleset 7 of o/r requires checks on main and reads current_user_can_bypass: never'
}

@test "--outage on a pick of a whole tier, or one that reaches the rust, notes or ui tier, is refused" {
  outage_on
  echo 'unit: all 2700 files (full: the change touches tests/helpers)' >"$NOTES_FIXTURE/pick.unit.err"
  land_outage
  refused 'tests/pick.sh picks a whole tier (unit: all 2700 files (full: the change touches tests/helpers))'
  rm "$NOTES_FIXTURE/pick.unit.err"
  echo .local/src/notes-cli >"$NOTES_FIXTURE/pick.rust"
  land_outage
  refused 'the change reaches the rust tier (.local/src/notes-cli)'
}

@test "--outage on a head with checks, an open run, a push under 30 minutes old or no push on record is refused" {
  outage_on
  twin_rollup "$(twin_entry gate tests SUCCESS 1 2)"
  land_outage
  refused 'the head 0123456789abcdef lists 1 checks, so the gate judges it'
  rm "$NOTES_FIXTURE/checks.rollup"
  echo 2 >"$NOTES_FIXTURE/runs.queued"
  land_outage
  refused '2 runs are open on the head'
  printf '0123456789abcdef refs/remotes/origin/pr-42@{%s}\n' "$(($(date +%s) - 600))" >"$NOTES_FIXTURE/reflog"
  land_outage
  refused '0123456789abcdef reached origin/pr-42 10m ago, and --outage needs 30m with no checks'
  # an older entry for another sha does not count: the clock is this head's
  printf 'ffff refs/remotes/origin/pr-42@{%s}\n' "$(($(date +%s) - 7200))" >"$NOTES_FIXTURE/reflog"
  land_outage
  refused 'this checkout has no record of when 0123456789abcdef reached origin/pr-42'
}

@test "--outage with a red run, or no worker whose docker answers, merges nothing" {
  outage_on
  printf 'not ok 1 a thing\noutage-run: 3 tests\n' >"$NOTES_FIXTURE/run.out"
  echo 1 >"$NOTES_FIXTURE/run.rc"
  land_outage
  assert_output --partial 'outage: not ok 1 a thing'
  refused 'the run on w1 exited 1, so nothing merged' 1 outage-run
  echo 255 >"$NOTES_FIXTURE/docker.rc"
  land_outage
  refused 'no fleet worker answered with docker and a checkout of o/r (w1), and the outage run never runs on this machine' 1 outage-run
  # a base that moved during a green run: GitHub would merge into another
  rm "$NOTES_FIXTURE/docker.rc" "$NOTES_FIXTURE/run.rc"
  printf 'outage-run: 3 tests\n' >"$NOTES_FIXTURE/run.out"
  printf '0123456789abcdef\nfeedfeedfeedfeed\n' >"$NOTES_FIXTURE/base.seq"
  land_outage
  refused 'origin/main moved past 0123456789ab during the run' 2 outage-run
}

@test "--outage takes the first worker with docker and a checkout of the repo, and on a head with no workflow it is refused" {
  outage_on
  export FLEET_HOSTS_JSON='{"name":"w1","dest":"u@192.0.2.40","port":22,"repos":["/w1/other"],"local":false}
{"name":"w2","dest":"u@192.0.2.41","port":22,"repos":["/w2/.dotfiles"],"local":false}'
  echo 1 >"$NOTES_FIXTURE/probe.192.0.2.40"
  : >"$NOTES_FIXTURE/ci.shape"
  land_outage
  assert_success
  assert_line 'outage: green on w2: lint and 3 tests'
  run grep "'outage-run' 'o/r'" "$LOG"
  assert_output --partial 'u@192.0.2.41'
  assert_output --partial "'/w2/.dotfiles'"
  run grep -c "'--probe' 'o/r' '/w1/other'" "$LOG"
  assert_output 1
  # no workflow on the head: no GitHub check gates it, so there is nothing to break glass on
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  : >"$NOTES_FIXTURE/no.workflows" && : >"$LOG"
  land_outage
  refused 'the head has no workflow, so no GitHub check gates it'
}

@test "--outage replaces an earlier Outage-land line, and a re-run on the merged PR still files tests.yml from it" {
  outage_on
  outage_board
  printf 'The change.\n\nOutage-land: GitHub: old, w9, 1 tests\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  : >"$NOTES_FIXTURE/ci.shape"
  land_outage
  assert_success
  run grep '^Outage-land:' "$NOTES_FIXTURE/body"
  assert_output 'Outage-land: GitHub: Actions delayed (major), w1, 3 tests'
  # a record step that failed after the merge is re-run without --outage: the body's line still queues the run
  : >"$LOG"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: #42 already MERGED, recording it'
  assert_line --partial 'outage: outage-ci-42-r filed on the dotfiles board, the queue takes it from there: tests.yml on main once Actions is back'
  run grep -cF 'o/r#42 merged at fedcba987654 by agent-land --outage (Outage-land: GitHub: Actions delayed (major), w1, 3 tests)' "$LOG"
  assert_output 1
}

@test "--outage --dry-run prints the gate and the worker command, and runs neither" {
  outage_on
  run "$LAND" 42 --item ship --outage --dry-run
  assert_success
  assert_output --partial 'outage: instead of checks: provider-status --json GitHub (an open incident on Actions or Webhooks)'
  assert_output --partial 'fleet_host_run <worker> timeout 1800 bash -c "$(outage_script)" outage-run <owner>/<repo> 42'
  run grep -c 'ssh\|pick ' "$LOG"
  assert_output 0
}

# outage_script on real git: an origin with main and refs/pull/42/head, a checkout of it on the "worker",
# and a tests/docker.sh that logs each call to worker.log with the merge's two parents
@test "outage_script tests the merge of the PR head into its base, in a worktree it removes, and counts the picked tests" {
  rm "$SANDBOX/bin/git"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t XDG_CACHE_HOME="$SANDBOX/cache"
  local src="$SANDBOX/src" origin="$SANDBOX/o/r" clone="$SANDBOX/w1/.dotfiles" base head
  git init -q --bare -b main "$origin"
  git init -q -b main "$src"
  mkdir -p "$src/tests/unit"
  printf '#!/bin/sh\nexit 0\n' >"$src/tests/bootstrap.sh"
  cat >"$src/tests/docker.sh" <<EOF
#!/bin/sh
echo "\$TEST_IMAGE_KIND \$* \$(git rev-parse HEAD^1 HEAD^2 | paste -sd' ')" >>"$SANDBOX/worker.log"
[ ! -f "$SANDBOX/red" ] || { echo red; exit 1; }
EOF
  printf '@test "a" { :; }\n@test "b" { :; }\n' >"$src/tests/unit/a.bats"
  chmod +x "$src/tests/bootstrap.sh" "$src/tests/docker.sh"
  git -C "$src" add -A && git -C "$src" commit -qm base && git -C "$src" push -q "$origin" main
  base=$(git -C "$src" rev-parse HEAD)
  git -C "$src" checkout -qb pr && echo x >"$src/x" && git -C "$src" add x && git -C "$src" commit -qm pr
  head=$(git -C "$src" rev-parse HEAD)
  git -C "$src" push -q "$origin" "HEAD:refs/pull/42/head"
  git clone -q "$origin" "$clone"
  . "$REPO_ROOT/.local/src/agent-land/lib/outage.sh"
  run bash -c "$(outage_script)" outage-run o/r 42 "$head" "$base" unit/a.bats "$SANDBOX/none" "$clone"
  assert_success
  assert_line 'outage-run: 2 tests'
  run cat "$SANDBOX/worker.log"
  assert_line "lean lint $base $head"
  assert_line "lean --run tests/secret-scan.sh $base $head"
  assert_line "editors test-files FILES=unit/a.bats $base $head"
  run git -C "$clone" worktree list
  assert_output --partial ' [main]'
  [ "${#lines[@]}" -eq 1 ]
  run git -C "$clone" for-each-ref refs/agent-land
  assert_output ''
  # a red run exits 1 and cleans up the same; a head origin does not serve exits 3
  : >"$SANDBOX/red"
  run bash -c "$(outage_script)" outage-run o/r 42 "$head" "$base" unit/a.bats "$clone"
  assert_failure 1
  run git -C "$clone" worktree list
  assert_output --partial ' [main]'
  [ "${#lines[@]}" -eq 1 ]
  run bash -c "$(outage_script)" outage-run o/r 42 "$base" "$base" unit/a.bats "$clone"
  assert_failure 3
  assert_output "#42's head on origin is not $base"
  run bash -c "$(outage_script)" outage-run x/y 42 "$head" "$base" unit/a.bats "$clone"
  assert_failure 3
  assert_output --partial 'no checkout of x/y'
  # --probe: this worker has a checkout of the repo and its docker answers, and runs nothing else
  printf '#!/bin/sh\necho 27.0\n' >"$SANDBOX/bin/docker" && chmod +x "$SANDBOX/bin/docker"
  run bash -c "$(outage_script)" outage-run --probe o/r "$SANDBOX/none" "$clone"
  assert_success
  assert_output '27.0'
  run bash -c "$(outage_script)" outage-run --probe x/y "$clone"
  assert_failure 3
}
