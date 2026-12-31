#!/usr/bin/env bats
# fleet-dispatch, adopt-prs: a stranded or blocked PR that no queue item names gets an owner item (ar-4011), reap settles
# an owner item whose PR closed unmerged by decision as done, dropping its row (ar-7876), and promoting its row once the PR merged closes it (ar-9574).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in
# fleet_dispatch/common.bash.

load 'common'

# stranded <ref> <checks> <mergeable> [url] [class] -- one PR fleet-bench prs lists as stranded (or class) with no
# owner, read at head PR_HEAD (the sha gh_head answers)
stranded() {
  local url=${4:-https://github.com/${1%#*}/pull/${1##*#}}
  jq -nc --arg r "$1" --arg c "$2" --arg m "$3" --arg u "$url" --arg k "${5:-stranded}" \
    --arg h "${PR_HEAD:-0123456789abcdef0123456789abcdef01234567}" \
    '{ref: $r, url: $u, head: $h, checks: $c, mergeable: $m, title: "fix(x): work", class: $k, owner: null}' >> "$SANDBOX/prs.jsonl"
}

# adopt_prs [--dry-run] -- the native verb, as the pass runs it, over the report the watch's probe left in the bench
# store: the PRs stranded() wrote, PRS_AGE_H hours old (0)
adopt_prs() {
  mkdir -p "$HOME/.agent/bench"
  jq -sc --argjson h "${PRS_AGE_H:-0}" '{as_of: (now - $h * 3600 | floor), prs: .}' "$SANDBOX/prs.jsonl" > "$HOME/.agent/bench/prs.json"
  "$REPO_ROOT/.local/bin/fleet-dispatch" adopt-prs "$@"
}

# gh_head -- gh answers any read with one head sha
gh_head() {
  stub gh 'echo "gh $*" >> "$NOTES_FIXTURE/calls.log"; echo 0123456789abcdef0123456789abcdef01234567'
}

@test "adopt-prs: a stranded PR with no item gets a queued owner item: green and conflicting a lander, red fix-ci" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#1 SUCCESS MERGEABLE
  stranded o/game#2 FAILURE MERGEABLE
  stranded o/game#3 FAILURE CONFLICTING
  gh_head
  run adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#1 as pr-o-game-1 (land)'
  local h=0123456789abcdef0123456789abcdef01234567
  assert_equal "$(agent-queue show pr-o-game-1 --json | jq -r '[.state, .mode, .pr, .pr_owner, .land_tries, .tags] | join("|")')" "queued|oneshot|o/game#1|land|1 $h|adopt"
  assert_equal "$(agent-queue show pr-o-game-2 --json | jq -r '[.state, .pr_owner, .fix_tries] | join("|")')" "queued|fix|1 $h"
  assert_equal "$(agent-queue show pr-o-game-3 --json | jq -r '[.state, .pr_owner, .land_tries] | join("|")')" "queued|land|1 $h conflict"
  # The brief its session gets is the one own_parked_pr's requeue gets.
  run item_brief "$(agent-queue show pr-o-game-3 --json)" claude
  assert_output --partial 'in conflict with its base'
  run item_brief "$(agent-queue show pr-o-game-2 --json)" claude
  assert_output --partial '/fix-ci o/game#2'
}

# ar-12812: 21 of the 29 PRs pr-blocked named on 2026-12-31 sat in conflict owned by an item returned to its board row,
# which waits on that row's gate, and adopt-prs took no PR with an owner. Each now gets a keeper that fixes it, lands nothing.
@test "adopt-prs: a blocked PR of an item returned to its row gets a fix-ci keeper for that item, once per head" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  local h=0123456789abcdef0123456789abcdef01234567 back='{"slug":"ar-1","state":"done","returned":"agent-runtime:ar-1"}'
  # owned <ref> <checks> <mergeable> <owner> -- stranded()'s blocked PR, owned as fleet-bench's owners reads it
  owned() { stranded "$1" "$2" "$3" "" blocked; jq -c --argjson o "$4" 'if .ref == $r then .owner = $o else . end' --arg r "$1" "$SANDBOX/prs.jsonl" > "$SANDBOX/prs.tmp"; mv "$SANDBOX/prs.tmp" "$SANDBOX/prs.jsonl"; }
  owned o/game#4 SUCCESS CONFLICTING "$back"
  owned o/game#5 FAILURE MERGEABLE "$back"
  # NEGATIVE CONTROLS: a live owner works its PR, and a held returned item's PR stays parked
  owned o/game#6 FAILURE CONFLICTING '{"slug":"ar-2","state":"running"}'
  owned o/game#7 FAILURE CONFLICTING '{"slug":"ar-3","state":"done","returned":"agent-runtime:ar-3","held":"hold/x"}'
  gh_head
  run adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#4 as pr-o-game-4-keep-0123456 (fix-ci for ar-1)'
  assert_equal "$(agent-queue show pr-o-game-4-keep-0123456 --json | jq -r '[.state, .pr, .pr_owner, .fix_tries, .keeps, .from] | join("|")')" "queued|o/game#4|fix|1 $h conflict|ar-1|auto:adopt"
  assert_equal "$(agent-queue show pr-o-game-5-keep-0123456 --json | jq -r '[.state, .pr_owner, .fix_tries, .keeps] | join("|")')" "queued|fix|1 $h|ar-1"
  refute_output --partial 'o/game#6'
  refute_output --partial 'o/game#7'
  # Its session fixes the conflict and is told the returned item lands it, never a lander
  run item_brief "$(agent-queue show pr-o-game-4-keep-0123456 --json)" claude
  assert_output --partial '/fix-ci o/game#4'
  assert_output --partial 'its item ar-1 went back to its board row'
  assert_output --partial 'Never close the PR either: ar-1 lands it'
  refute_output --partial 'the human merges it'
  # once per head: the same report adopts nothing more
  run adopt_prs
  refute_output --partial 'adopted'
}

@test "adopt-prs: a stranded PR that changes .github/workflows is stamped needs:workflow-scope, one too big for GitHub's files list from the checkout, one that does not is not (ar-8572)" {
  # #23's diff is too big for GitHub to list (422 not_available): agent-core forge files reads base...head from the
  # project's clone, whose remote is named o/game so forge_pr::pr_dir trusts it; its head adds a workflow.
  git init -q --bare "$SANDBOX/o/game.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin "$SANDBOX/o/game.git"
  git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  base=$(git -C "$SANDBOX/repos/game" rev-parse HEAD)
  mkdir -p "$SANDBOX/repos/game/.github/workflows"; : > "$SANDBOX/repos/game/.github/workflows/ci.yml"
  : > "$SANDBOX/repos/game/.github/workflows/"$'d\303\251ploy.yml' # git quotes this name unless told not to
  git -C "$SANDBOX/repos/game" add -A; git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t commit -q -m head
  head=$(git -C "$SANDBOX/repos/game" rev-parse HEAD)
  git -C "$SANDBOX/repos/game" push -q origin "$head:refs/heads/big" "$base:refs/heads/main"
  git -C "$SANDBOX/repos/game" reset -q --hard "$base"
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#21 SUCCESS MERGEABLE
  stranded o/game#22 SUCCESS MERGEABLE
  stranded o/game#23 SUCCESS MERGEABLE
  gh_head
  stub gh 'case "$*" in "api repos/o/game/pulls/21/files "*) printf "src/a.rs\n.github/workflows/ci.yml\n" ;; "api repos/o/game/pulls/22/files "*) echo src/b.rs ;;
    "api repos/o/game/pulls/23/files "*) echo "{\"errors\":[{\"code\":\"not_available\"}],\"status\":\"422\"}"; exit 1 ;;
    "pr view 23 -R o/game --json baseRefOid,headRefOid "*) echo "'"$base $head"'" ;; *) echo 0123456789abcdef0123456789abcdef01234567 ;; esac'
  run adopt_prs
  assert_success
  assert_equal "$(agent-queue show pr-o-game-21 --json | jq -r .tags)" "adopt needs:workflow-scope"
  assert_equal "$(agent-queue show pr-o-game-22 --json | jq -r .tags)" "adopt"
  assert_equal "$(agent-queue show pr-o-game-23 --json | jq -r .tags)" "adopt needs:workflow-scope"
  # --lines reads the same diff with each file's count of lines added and deleted (fleet-dispatch's file locks)
  run agent-core forge files --lines o/game 23 "$SANDBOX/repos/game"
  assert_success
  assert_output "$(printf '0\t.github/workflows/%s\n' ci.yml $'d\303\251ploy.yml')"
  # GitHub lists at most 3000 files and says nothing of the rest: a list that long is read from git too, and one under it is not
  stub gh 'case "$*" in "api repos/o/game/pulls/23/files "*) seq 3000 ;; "api repos/o/game/pulls/22/files "*) seq 2999 ;;
    "pr view 23 -R o/game --json baseRefOid,headRefOid "*) echo "'"$base $head"'" ;; *) exit 1 ;; esac'
  run agent-core forge files o/game 23 "$SANDBOX/repos/game"
  assert_success
  assert_output "$(printf '.github/workflows/%s\n' ci.yml $'d\303\251ploy.yml')"
  # With no checkout named it reads the project's own (dispatch's file locks name none)
  run agent-core forge files --lines o/game 23
  assert_success
  assert_output "$(printf '0\t.github/workflows/%s\n' ci.yml $'d\303\251ploy.yml')"
  run agent-core forge files o/game 22 "$SANDBOX/repos/game"
  assert_success
  assert_line --index 2998 2999
}

@test "agent-core forge files: each failure with nothing to list says why on stdout: a too-big diff with no checkout, no base and head, an unreadable checkout, an empty error body (ar-9057)" {
  git -c init.defaultBranch=main init -q "$SANDBOX/empty"
  stub gh 'case "$*" in "api repos/o/game/pulls/30/files "*|"api repos/o/game/pulls/31/files "*|"api repos/o/game/pulls/32/files "*) echo "{\"errors\":[{\"code\":\"not_available\"}],\"status\":\"422\"}"; exit 1 ;;
    "api repos/o/game/pulls/33/files "*) echo "{\"message\":\"Not Found\"}"; exit 1 ;; "api repos/o/game/pulls/34/files "*) exit 1 ;;
    "pr view 31 "*) exit 1 ;; "pr view 32 "*) echo "aaaa bbbb" ;; esac'
  run agent-core forge files o/game 30
  assert_failure 1
  assert_output --partial 'the diff of o/game#30 is too big for GitHub to list and no checkout'
  run agent-core forge files o/game 31 "$SANDBOX/empty"
  assert_failure 1
  assert_output --partial 'gh pr view gave no base and head'
  run agent-core forge files o/game 32 "$SANDBOX/empty"
  assert_failure 1
  assert_output --partial 'git fetch in'
  run agent-core forge files o/game 33
  assert_failure 1
  assert_output '{"message":"Not Found"}'
  run agent-core forge files o/game 34
  assert_failure 1
  assert_output --partial 'no error body on stdout'
}

@test "workflow-scope: a Forgejo PR recorded as a bare number is not stamped, the scope is a gh token's (ar-11166)" {
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin https://git.example.test/o/game.git
  project game beta "$SANDBOX/repos/game"
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'cat >/dev/null; echo "[{\"filename\":\".github/workflows/ci.yml\"}]"'
  stub gh 'case "$*" in "api repos/o/game/pulls/12/files "*) echo .github/workflows/ci.yml ;; *) exit 1 ;; esac'
  run dispatch_store workflow-scope --pr 12 <<<'{"slug":"fj","project":"game","tags":"docs"}'
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: the same number and files on GitHub are stamped
  git -C "$SANDBOX/repos/game" remote set-url origin https://github.com/o/game.git
  run dispatch_store workflow-scope --pr 12 <<<'{"slug":"gh","project":"game","tags":"docs"}'
  assert_success
  assert_output 'docs needs:workflow-scope'
}

@test "adopt-prs: a workflow-scope stamp that cannot read a too-big PR's files logs why, not an empty ()  (ar-9057)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#24 SUCCESS MERGEABLE
  gh_head
  stub gh 'case "$*" in "api repos/o/game/pulls/24/files "*) echo "{\"errors\":[{\"code\":\"not_available\"}],\"status\":\"422\"}"; exit 1 ;; *) echo 0123456789abcdef0123456789abcdef01234567 ;; esac'
  run adopt_prs
  assert_success
  assert_equal "$(agent-queue show pr-o-game-24 --json | jq -r .tags)" "adopt"
  run cat "$FLEET_DISPATCH_JOURNAL"
  assert_output --partial 'the files of PR o/game#24 could not be read (the diff of o/game#24 is too big for GitHub to list and no checkout was given to read it from)'
}

@test "adopt-prs: a stranded Forgejo PR (host/owner/repo#N) gets an owner item recorded with its forge host, its head read from its forge's API, never gh pr view; one on a host not listed is left alone (ar-9902, ar-12883)" {
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example/o/game.git
  project game beta "$SANDBOX/repos/game"
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  : > "$SANDBOX/prs.jsonl"
  local h=fedcba9876543210fedcba9876543210fedcba98
  PR_HEAD=$h stranded git.example/o/game#9 SUCCESS UNKNOWN https://git.example/o/game/pulls/9
  PR_HEAD=$h stranded git.example/o/game#10 FAILURE UNKNOWN https://git.example/o/game/pulls/10
  # #11 names git.other, which is not a listed Forgejo host, so the forge lookup cannot confirm it.
  stranded git.other/o/game#11 SUCCESS UNKNOWN https://git.other/o/game/pulls/11
  gh_head
  # Forgejo's API answers #9 and #10 open at head h.
  jq -cn --arg h "$h" '{number: 9, state: "open", merged: false, head: {sha: $h}}' > "$NOTES_FIXTURE/fj.pr"
  stub curl-fj 'cat >/dev/null; url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"
case "$url" in */pulls/9 | */pulls/10) cat "$NOTES_FIXTURE/fj.pr" ;; *) exit 22 ;; esac'
  run adopt_prs
  assert_success
  assert_output "$(printf '%s\n' 'adopted git.example/o/game#9 as pr-o-game-9 (land)' 'adopted git.example/o/game#10 as pr-o-game-10 (fix-ci)')"
  [ -z "$(agent-queue show pr-o-game-11 --json 2>/dev/null)" ] || fail "pr-o-game-11 was adopted on a ref that reads another forge"
  run cat "$FLEET_DISPATCH_JOURNAL"
  assert_output --partial 'adopt-prs: PR git.other/o/game#11 is stranded, but the forge lookup did not confirm'
  assert_equal "$(agent-queue show pr-o-game-9 --json | jq -r '[.state, .mode, .pr, .pr_owner, .land_tries, .tags] | join("|")')" "queued|oneshot|git.example/o/game#9|land|1 $h|adopt"
  assert_equal "$(agent-queue show pr-o-game-10 --json | jq -r '[.state, .pr, .pr_owner, .fix_tries] | join("|")')" "queued|git.example/o/game#10|fix|1 $h"
  run grep -qE '/repos/o/game/pulls/9([?]|$)' "$NOTES_FIXTURE/fj.urls"
  assert_success
  assert_not_called 'gh pr view'
}

@test "adopt-prs: a Forgejo PR keeps its host through a worker's mirror and merge proof (ar-12883)" {
  local co="$SANDBOX/repos/game" ref=git.example.test/o/game#12 h=1111111111111111111111111111111111111111
  git -c init.defaultBranch=main init -q "$co"
  git -C "$co" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  git -C "$co" remote add origin https://github.com/O/game.git
  OID=$(git -C "$co" rev-parse HEAD)
  project game beta "$co"
  fj_checkout
  fj_pr open
  printf '[]' > "$NOTES_FIXTURE/fj.status"
  : > "$SANDBOX/prs.jsonl"
  PR_HEAD=$h stranded "$ref" SUCCESS MERGEABLE https://git.example.test/o/game/pulls/12
  gh_script 'echo "gh $*" >> "$NOTES_FIXTURE/calls.log"; echo OPEN'
  run adopt_prs
  assert_success
  assert_output --partial "adopted $ref as pr-o-game-12"
  local it
  it=$(agent-queue show pr-o-game-12 --json)
  assert_equal "$(jq -r .pr <<<"$it")" "$ref"
  # A worker can lack the canonical marker and see the same repo only on GitHub.
  rm -rf "$co/.forgejo"
  git -C "$co" remote remove forgejo
  gh_script 'echo "gh $*" >> "$NOTES_FIXTURE/calls.log"; echo MERGED'
  # The checkout's own: the read finds forgejo-token beside its binary, which the sandbox's copy has none of.
  run "$REPO_ROOT/.local/bin/agent-queue" glue pr-state "$ref" --now
  assert_success
  assert_output OPEN
  run item_brief "$it" claude
  assert_output --partial 'Forgejo'
  refute_output --partial 'gh pr view'
  run bash -c 'printf "%s" "$1" | "$2/.local/bin/fleet-dispatch" store headless-land -- pr-o-game-12 "$3" "$4"' _ "$it" "$REPO_ROOT" "$ref" "$h"
  assert_failure 1
  assert_not_called 'gh pr view'
  assert_equal "$(agent-queue show pr-o-game-12 --json | jq -r .state)" queued
  # Once this PR merges, its own forge supplies the proof, with no mirror lookup.
  fj_pr merged
  run "$REPO_ROOT/.local/bin/agent-queue" glue pr-state "$ref" --now
  assert_success
  assert_output MERGED
}

@test "adopt-prs: pending checks, a PR on neither forge, an unmapped repo and a PR whose item closed are left alone" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#4 PENDING MERGEABLE
  stranded o/game#5 SUCCESS UNKNOWN https://git.example/o/game/pulls/5
  stranded o/nowhere#6 SUCCESS MERGEABLE
  stranded o/game#7 SUCCESS MERGEABLE
  agent-queue add --project game --slug pr-o-game-7 "chore(review): land or close stranded PR o/game#7" >/dev/null
  agent-queue move pr-o-game-7 done --status failed >/dev/null
  gh_head
  run adopt_prs
  assert_success
  refute_output --partial adopted
  for s in pr-o-game-4 pr-o-game-5 pr-o-nowhere-6; do [ -z "$(agent-queue show "$s" --json 2>/dev/null)" ] || fail "$s was adopted"; done
  assert_equal "$(agent-queue show pr-o-game-7 --json | jq -r .state)" done
  assert_not_called 'gh pr view'
}

@test "adopt-prs: --dry-run names what it would adopt and writes nothing" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#8 FAILURE MERGEABLE
  gh_head
  run adopt_prs --dry-run
  assert_success
  assert_output 'would adopt o/game#8 as pr-o-game-8 (fix-ci)'
  [ -z "$(agent-queue show pr-o-game-8 --json 2>/dev/null)" ] || fail "the dry run queued pr-o-game-8"
  assert [ ! -e "$FLEET_DISPATCH_DIR/adopt-prs" ]
}

@test "adopt-prs: a report over two hours old, or none, adopts nothing and says so; a fresh one with a PR closed since adopts only the open one (ar-11090)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#51 SUCCESS MERGEABLE
  stranded o/game#52 SUCCESS MERGEABLE
  gh_head
  PRS_AGE_H=3 run adopt_prs
  assert_failure 1
  assert_output --partial 'no PR was adopted (prs.json: last written 3h ago)'
  rm "$HOME/.agent/bench/prs.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" adopt-prs
  assert_failure 1
  assert_output --partial 'no PR was adopted (prs.json: '
  # gh's own -q filter runs over the PR's state, as the real one does.
  stub gh 'case "$*" in "pr view 51 "*) s=MERGED ;; *) s=OPEN ;; esac
while [ $# -gt 0 ]; do case "$1" in -q|--jq) q=$2 ;; esac; shift; done
jq -nr --arg s "$s" "{state: \$s, headRefOid: \"0123456789abcdef0123456789abcdef01234567\"} | ${q:-.}"'
  run adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#52 as pr-o-game-52 (land)'
  refute_output --partial 'o/game#51'
  run cat "$FLEET_DISPATCH_JOURNAL"
  assert_output --partial 'PR o/game#51 is stranded, but it is no longer open'
}

@test "adopt-prs: a PR pushed to since the report, or one a report without heads lists, is not adopted on the old head's checks; its neighbour at the report's head is (ar-11090)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  # The report read #55 red at a head its author has since pushed past.
  PR_HEAD=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa stranded o/game#55 FAILURE MERGEABLE
  stranded o/game#56 FAILURE MERGEABLE
  stranded o/game#57 FAILURE MERGEABLE
  jq -c 'if .ref == "o/game#57" then del(.head) else . end' "$SANDBOX/prs.jsonl" > "$SANDBOX/p2" && mv "$SANDBOX/p2" "$SANDBOX/prs.jsonl"
  gh_head
  run adopt_prs
  assert_success
  assert_output 'adopted o/game#56 as pr-o-game-56 (fix-ci)'
  run cat "$FLEET_DISPATCH_JOURNAL"
  assert_output --partial 'PR o/game#55 is stranded, but its head is not the one the report read'
  assert_output --partial 'PR o/game#57 is stranded, but its head is not the one the report read'
}

@test "adopt-prs: a PR another item came to own after the report was written gets no second owner; its neighbour is still adopted (ar-11090)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#53 SUCCESS MERGEABLE
  stranded o/game#54 SUCCESS MERGEABLE
  agent-queue add --project game --slug taken-by-hand "fix(x): work" >/dev/null
  AQ_PR_PROVEN=1 agent-queue set taken-by-hand pr=o/game#53 >/dev/null
  gh_head
  run adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#54 as pr-o-game-54 (land)'
  refute_output --partial 'o/game#53'
  [ -z "$(agent-queue show pr-o-game-53 --json 2>/dev/null)" ] || fail "o/game#53 got a second owner"
  run cat "$FLEET_DISPATCH_JOURNAL"
  assert_output --partial 'PR o/game#53 is stranded, but taken-by-hand owns it since the report'
}

@test "adopt-prs: once it queues an owner it rechecks each adopt watch in its own unit, outside the pass, and that recheck is no new probe for adopt_due; with none queued it rechecks nothing (ar-10386)" {
  export ADOPT_WATCH_DIR="$SANDBOX/watch"
  mkdir -p "$ADOPT_WATCH_DIR" "$FLEET_DISPATCH_DIR"
  echo TRIP > "$ADOPT_WATCH_DIR/pr-stranded.state"; touch "$ADOPT_WATCH_DIR/pr-stranded.lastrun"
  # The loop's recheck writes a fresh lastrun and, with a PR still unowned elsewhere, keeps TRIP.
  stub watch-companion-loop "echo \"\$*\" >> '$NOTES_FIXTURE/watch.calls'; touch '$ADOPT_WATCH_DIR/'\"\$2\".lastrun; echo TRIP; exit 1"
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; while [ "${1#-}" != "$1" ]; do [ "$1" != -- ] || { shift; break; }; shift; done; exec "$@"'
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"; gh_head
  : > "$NOTES_FIXTURE/watch.calls"
  adopt_prs >/dev/null
  assert [ ! -s "$NOTES_FIXTURE/watch.calls" ]
  stranded o/game#41 SUCCESS MERGEABLE
  run adopt_prs
  assert_success
  assert_output 'adopted o/game#41 as pr-o-game-41 (land)'
  assert_equal "$(cat "$NOTES_FIXTURE/watch.calls")" "$(printf '%s\n' 'recheck pr-stranded' 'recheck pr-blocked')"
  # The stub runs the unit's command in place; the pass itself only starts the unit, by its one name.
  run grep -c -- '--unit=fleet-dispatch-adopt-recheck' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # The recheck's probe is no newer than the adoption, so the next pass's adopt is not due (passentry.rs watch_tripped).
  [ ! "$ADOPT_WATCH_DIR/pr-stranded.lastrun" -nt "$FLEET_DISPATCH_DIR/adopt-prs" ] || fail "the recheck read as a new probe"
}

@test "adopt-prs: it adopts a blocked PR nobody owns, never a blocked PR with an item or one only aged (ar-9893)" {
  export ADOPT_WATCH_DIR="$SANDBOX/watch"
  mkdir -p "$ADOPT_WATCH_DIR" "$FLEET_DISPATCH_DIR"
  echo OK > "$ADOPT_WATCH_DIR/pr-stranded.state"; touch "$ADOPT_WATCH_DIR/pr-stranded.lastrun"
  echo TRIP > "$ADOPT_WATCH_DIR/pr-blocked.state"; touch "$ADOPT_WATCH_DIR/pr-blocked.lastrun"
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#31 SUCCESS CONFLICTING '' blocked
  stranded o/game#32 FAILURE MERGEABLE '' blocked
  stranded o/game#33 FAILURE MERGEABLE '' aged
  jq -c '.ref = "o/game#34" | .class = "blocked" | .owner = {slug: "x", state: "review"}' <<<"$(tail -n 1 "$SANDBOX/prs.jsonl")" >> "$SANDBOX/prs.jsonl"
  gh_head
  run adopt_prs
  assert_success
  assert_output "$(printf '%s\n' 'adopted o/game#31 as pr-o-game-31 (land)' 'adopted o/game#32 as pr-o-game-32 (fix-ci)')"
  assert_equal "$(agent-queue show pr-o-game-31 --json | jq -r '[.state, .pr_owner, .land_tries] | join("|")')" "queued|land|1 0123456789abcdef0123456789abcdef01234567 conflict"
  run agent-queue show pr-o-game-31 --json
  assert_output --partial 'PR o/game#31 blocked with no item'
  # Adopted once a probe: the same TRIP with no newer probe is not due again (passentry.rs watch_tripped).
  [ ! "$ADOPT_WATCH_DIR/pr-blocked.lastrun" -nt "$FLEET_DISPATCH_DIR/adopt-prs" ] || fail "the adoption left the probe due"
}

@test "adopt-prs: a blocked PR whose body names a running item stays that item's, though the item has not recorded it; one whose named item is gone is adopted (ar-11358)" {
  project game beta "$SANDBOX/repos/game"
  # ar-11238's shape: running, its pr: only the PR it already landed
  started_item ar-11238 lab:game-agent-31
  sed -i 's|^slug: ar-11238$|&\npr: o/other#4081|' "$(grep -rl '^slug: ar-11238$' "$AGENT_QUEUE_DIR/running")"
  # the real fleet-bench over a canned GitHub search: both PRs red, their last commit 5h old
  stub fleet-bench "exec '$REPO_ROOT/.local/bin/fleet-bench' \"\$@\""
  stub schedules-sync 'echo "[]"'
  export SCHEDULES_SYNC="$SANDBOX/bin/schedules-sync" BENCH_BRANCHES_CMD=true
  local c; c=$(date -u -d '5 hours ago' +%FT%TZ)
  jq -cn --arg c "$c" '
    def node($n; $body): {number: $n, title: "fix(x): work", body: $body, isDraft: false, createdAt: $c, updatedAt: $c, mergeable: "MERGEABLE",
      isInMergeQueue: false, url: "https://github.com/o/game/pull/\($n)", headRefName: "b\($n)", headRefOid: "0123456789abcdef0123456789abcdef01234567", repository: {nameWithOwner: "o/game"},
      commits: {nodes: [{commit: {committedDate: $c, statusCheckRollup: {state: "FAILURE", contexts: {totalCount: 0, nodes: []}}}}]}};
    {data: {search: {pageInfo: {hasNextPage: false}, nodes: [
      node(51; "Why.\r\n\r\nItem: ar-11238\r\nTask: ar-11238\r\n"), node(52; "Why.\n\nItem: ar-gone\n")]}}}' > "$SANDBOX/search.json"
  stub gh 'case "$*" in "api graphql "*) while [ $# -gt 0 ]; do [ "$1" = --jq ] && q=$2; shift; done; jq -c "$q" "'"$SANDBOX"'/search.json" ;;
    *) echo 0123456789abcdef0123456789abcdef01234567 ;; esac'
  run fleet-bench prs --json
  assert_success
  assert_equal "$(jq -c '[.prs[] | [.ref, .owner.slug, .class]]' <<<"$output")" '[["o/game#51","ar-11238","none"],["o/game#52",null,"blocked"]]'
  # adopt-prs reads the report that read left in the bench store, not one written by stranded()
  run "$REPO_ROOT/.local/bin/fleet-dispatch" adopt-prs
  assert_success
  assert_output 'adopted o/game#52 as pr-o-game-52 (fix-ci)'
  run agent-queue show pr-o-game-51
  assert_failure
}

@test "adopt-prs: one PR number in two repos gets two items, and a title with a newline stays one record" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#9 SUCCESS MERGEABLE
  stranded p/game#9 SUCCESS MERGEABLE
  jq -c '.title = "fix(x): two\nlines"' <<<"$(tail -n 1 "$SANDBOX/prs.jsonl")" > "$SANDBOX/last" &&
    { sed -i '$d' "$SANDBOX/prs.jsonl"; cat "$SANDBOX/last" >> "$SANDBOX/prs.jsonl"; }
  gh_head
  run adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#9 as pr-o-game-9'
  assert_output --partial 'adopted p/game#9 as pr-p-game-9'
  assert_equal "$(agent-queue show pr-p-game-9 --json | jq -r .pr)" 'p/game#9'
}

@test "adopt-prs: two PRs of a repo whose slug passes agent-queue's 40-character cut get two items" {
  project a-long-game-repository beta "$SANDBOX/repos/long"
  : > "$SANDBOX/prs.jsonl"
  stranded someorganization/a-long-game-repository#3501 SUCCESS MERGEABLE
  stranded someorganization/a-long-game-repository#3502 FAILURE MERGEABLE
  gh_head
  run adopt_prs
  assert_success
  refute_output --partial 'could not queue'
  local s1 s2
  s1=$(agent-queue list --json 2>/dev/null | jq -r 'select(.pr == "someorganization/a-long-game-repository#3501") | .slug')
  s2=$(agent-queue list --json 2>/dev/null | jq -r 'select(.pr == "someorganization/a-long-game-repository#3502") | .slug')
  [ -n "$s1" ] && [ -n "$s2" ] && [ "$s1" != "$s2" ] || fail "one item each was not filed: '$s1' '$s2'"
  [ "${#s1}" -le 40 ] && [[ $s1 == *-3501 ]] || fail "slug $s1 does not fit 40 or lost its PR number"
  # A second probe finds both by slug and adopts neither again.
  run adopt_prs
  refute_output --partial adopted
}

@test "adopt-prs: an argument it does not know is refused before anything is read or written" {
  : > "$SANDBOX/prs.jsonl"; gh_head
  run adopt_prs --dry
  assert_failure 2
  assert_output --partial 'usage: fleet-dispatch adopt-prs [--dry-run]'
  assert [ ! -e "$FLEET_DISPATCH_DIR/adopt-prs" ]
}

@test "adopt-prs: a board that refuses one PR stops only that PR" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#13 SUCCESS MERGEABLE
  stranded o/game#14 SUCCESS MERGEABLE
  stranded o/game#15 SUCCESS MERGEABLE
  gh_head
  # o/game#13's board refuses its row (exit 6); the PRs after it are still adopted.
  local real; real=$(command -v agent-queue)
  mkdir -p "$SANDBOX/wrap"
  printf '#!/usr/bin/env bash\nif [ "$1" = add ] && [[ " $* " == *" pr-o-game-13 "* ]]; then echo "agent-queue: game'"'"'s board refused pr-o-game-13 (the reason is above): nothing was filed or kept" >&2; exit 6; fi\nexec %q "$@"\n' "$real" > "$SANDBOX/wrap/agent-queue"
  chmod +x "$SANDBOX/wrap/agent-queue"
  FLEET_TOOL_STUBS="$SANDBOX/wrap" PATH="$SANDBOX/wrap:$PATH" run adopt_prs
  assert_success
  assert_output --partial 'could not queue pr-o-game-13'
  assert_output --partial 'adopted o/game#14 as pr-o-game-14 (land)'
  assert_output --partial 'adopted o/game#15 as pr-o-game-15 (land)'
  [ -z "$(agent-queue show pr-o-game-13 --json 2>/dev/null)" ] || fail "pr-o-game-13 was queued"
}

@test "adopt-prs: --dry-run lists every PR the real pass would adopt" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#16 SUCCESS MERGEABLE
  stranded o/game#17 FAILURE MERGEABLE
  gh_head
  run adopt_prs --dry-run
  assert_success
  assert_output "$(printf '%s\n' 'would adopt o/game#16 as pr-o-game-16 (land)' 'would adopt o/game#17 as pr-o-game-17 (fix-ci)')"
}

@test "adopt-prs: an off project's stranded PR gets no owner item (DISPATCH_OFF_PROJECTS)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#1 SUCCESS MERGEABLE
  gh_head
  DISPATCH_OFF_PROJECTS=game run adopt_prs
  assert_success
  refute_output --partial 'adopted'
  [ -z "$(item_state pr-o-game-1)" ]
  run grep -c 'adopt-prs: PR o/game#1 is stranded, but no worker covers game' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # Negative control: back on, the same PR is adopted.
  DISPATCH_OFF_PROJECTS='' run adopt_prs
  assert_output --partial 'adopted o/game#1 as pr-o-game-1 (land)'
}

# adopt_closed <tags> <comment> [from] -- pr_item's fix-crash as adopt-prs files it (from <from>, default auto:adopt,
# its row game gm-7 started, tags <tags>), its PR o/game#12 closed with <comment> made a second before the close, an older and a
# later comment that each cite a decision; gh runs its real -q filter for the close read. Ask ywriLY is answered
# close, ask keepIT answered keep, ask pendNG pending, ask othrPR answered close about #99.
adopt_closed() {
  pr_item CLOSED
  printf 'gm-7\t- [/] chore(review): land or close stranded PR o/game#12 <!-- id:gm-7 -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  f=$(qitem running fix-crash)
  sed -i "s/^from: .*/from: ${3:-auto:adopt}\nrow: game:gm-7\ntags: $1/; /^owner: human/d; /^profile: /d" "$f"
  sheet_asks
  printf 'id: ywriLY\nstatus: answered\nanswered_by: judge\nanswer: close\nquestion: close #12?\n' > "$HOME/.agent/asks/game/ywriLY.md"
  printf 'id: keepIT\nstatus: answered\nanswered_by: judge\nanswer: keep: it still lands\nquestion: close #12?\n' > "$HOME/.agent/asks/game/keepIT.md"
  printf 'id: pendNG\nstatus: pending\nquestion: close #12?\n' > "$HOME/.agent/asks/game/pendNG.md"
  printf 'id: othrPR\nstatus: answered\nanswered_by: judge\nanswer: close\nquestion: close #99?\n' > "$HOME/.agent/asks/game/othrPR.md"
  jq -n --arg b "$2" '{state: "CLOSED", closedAt: "2026-11-28T14:25:05Z", comments: [
    {body: "an earlier note: superseded by #77", createdAt: "2026-11-25T18:40:34Z"},
    {body: $b, createdAt: "2026-11-28T14:25:04Z"},
    {body: "a later comment, superseded by #99", createdAt: "2026-11-29T09:00:00Z"}]}' > "$NOTES_FIXTURE/pr.close.json"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *"--json closedAt,comments"*) jq -r "${@: -1}" "$NOTES_FIXTURE/pr.close.json" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
}

# ar-7876: pr-kblack0610-dotfiles-3595's session closed #3595 as superseded on ask ywriLY, reap failed the
# adopt item, its row ar-6458 went back to Next up and dispatch started it again on a PR already closed.
@test "reap: an adopt item whose PR closed citing an answered ask is cancelled as done and its row dropped, not re-queued" {
  adopt_closed adopt "Closing as superseded. The red was pool timeouts, not tests. Decision: ask ywriLY."
  run cmd_reap
  assert_success
  assert_output --partial 'cancelled queue item fix-crash as done (PR o/game#12 closed unmerged by decision)'
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Closing as superseded.'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  [ "$(qfield "$f" status)" = cancelled ] && [ "$(qfield "$f" cancel_as)" = done ] || fail "item not cancelled as done: $(cat "$f")"
  grep -qF -- '- [x] chore(review): land or close stranded PR o/game#12 <!-- id:gm-7 dropped: PR o/game#12 closed unmerged by decision: Closing as superseded.' \
    "$NOTES_FIXTURE/rows.game.agent" || fail "row not dropped: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row un-started, so dispatch would promote it again"
  ! grep -qs '"verdict":"failed"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" || fail "a close by decision was recorded failed"
  run cmd_reap
  refute_output --partial 'dropped'
  refute_output --partial 'un-started'
}

@test "reap: an adopt item's close that cites a superseding PR drops its row too; the close comment is the one made by the close" {
  adopt_closed adopt "Superseded by #3608, which runs fast shards as job pods."
  run cmd_reap
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Superseded by #3608'
}

@test "reap: an adopt item whose PR closed citing no decision still fails and un-starts its row" {
  # NEGATIVE CONTROL: the same reap and fixture, a comment with no decision in it. The older comment's
  # "superseded by #77" and the later one's "superseded by #99" were not made with the close, so neither is its reason.
  adopt_closed adopt "closing, this went stale"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  assert_output --partial 'un-started game: gm-7 (queue item fix-crash ended failed, stopped)'
  grep -qF -- '- [ ] chore(review)' "$NOTES_FIXTURE/rows.game.agent" || fail "row not handed back"
}

@test "reap: an adopt item whose PR closed on an ask still pending fails as before" {
  adopt_closed adopt "Closing on ask pendNG."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt item whose PR closed on an ask answered other than close fails as before" {
  adopt_closed adopt "Closing on Ask keepIT."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt item whose close comment cannot be read stays running, never failed" {
  adopt_closed adopt "Superseded by #3608."
  gh_script 'case "$*" in *"--json closedAt,comments"*) exit 1 ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item'
  refute_output --partial 'dropped'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  grep -q 'queue item fix-crash left: could not read the close comment of PR o/game#12' "$FLEET_DISPATCH_JOURNAL" || fail "no reason logged"
  # ar-7876 review: the pass's read of the closed PR cleared this wait each time, so it never asked.
  # Held DISPATCH_ORPHAN_HOURS, it asks once, logged once (ar-9811: no row), and parks on that ask: the item goes
  # back to its board row behind it, so no later pass reads the PR for it again.
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "queue item fix-crash (ask $id, returned to its board row behind ask $id)"
  grep -q 'reap has not read the close comment of PR o/game#12' "$HOME"/.agent/asks/*/"$id".md || fail "ask $id lacks the cause"
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "the wait outlived the park"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(grep -c 'could not read the close comment of PR o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_not_called 'ptask game --owner agent add'
}

@test "reap: an adopt item's close on its base at <sha>, the land brief's own reason, drops its row" {
  adopt_closed adopt "Closing: the fix is on its base at 76748adba."
  run cmd_reap
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Closing: the fix is on its base at 76748adba.'
}

@test "reap: a reply made after the close is no reason for it" {
  # The close carried no comment; a reply 3 s after it cites a decision.
  adopt_closed adopt "unused"
  jq '.comments |= [.[0], {body: "superseded by #3608", createdAt: "2026-11-28T14:25:08Z"}]' "$NOTES_FIXTURE/pr.close.json" > "$SANDBOX/c.json" &&
    mv "$SANDBOX/c.json" "$NOTES_FIXTURE/pr.close.json"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt PR read with no closedAt and no comments fails as before, never held as unread" {
  adopt_closed adopt "Superseded by #3608."
  printf '{"state": "CLOSED"}\n' > "$NOTES_FIXTURE/pr.close.json"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'could not read the close comment'
}

# fj_adopt_closed <comment> -- adopt_closed's item and comments, its PR o/game#12 on Forgejo (fj_checkout): the API
# answers it closed at adopt_closed's closedAt, its comments in the API's own shape (created_at), all in one reply as Forgejo sends them.
fj_adopt_closed() {
  adopt_closed adopt "$1"
  fj_checkout
  fj_pr closed
  jq -c '.closed_at = "2026-11-28T14:25:05Z"' "$NOTES_FIXTURE/fj.pr" > "$SANDBOX/p.json" && mv "$SANDBOX/p.json" "$NOTES_FIXTURE/fj.pr"
  echo '[]' > "$NOTES_FIXTURE/fj.status"
  jq -c '[.comments[] | {id: 1, body, created_at: .createdAt, user: {login: "kb"}}]' "$NOTES_FIXTURE/pr.close.json" > "$NOTES_FIXTURE/fj.comments"
}

# ar-10706: the Forgejo PR view read a Forgejo PR with no closedAt and no comments, so a Forgejo close by decision failed its item.
@test "reap: an adopt item whose Forgejo PR closed citing a superseding PR is cancelled as done and its row dropped, read from the API (ar-10706)" {
  fj_adopt_closed "Superseded by #3608, which runs fast shards as job pods."
  run cmd_reap
  assert_success
  assert_output --partial 'cancelled queue item fix-crash as done (PR o/game#12 closed unmerged by decision)'
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Superseded by #3608'
  grep -qx 'https://git.example.test/api/v1/repos/o/game/issues/12/comments' "$NOTES_FIXTURE/fj.urls" || fail "comments not read from the API: $(cat "$NOTES_FIXTURE/fj.urls")"
  assert_not_called 'closedAt,comments'
}

@test "reap: an adopt item whose Forgejo PR closed citing no decision still fails and un-starts its row (ar-10706)" {
  # NEGATIVE CONTROL: the same Forgejo read, a close comment with no decision; the older and later comments cite one.
  fj_adopt_closed "closing, this went stale"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
  refute_output --partial 'could not read the close comment'
}

@test "reap: a work item's PR closed by decision is no adopt close: it fails and its row goes back to be judged" {
  adopt_closed cleanup "Superseded by #3608. Decision: ask ywriLY." board:game:gm-7
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
  ! grep -q 'closedAt,comments' "$NOTES_FIXTURE/calls.log" || fail "a work item's close comment was read"
}

@test "reap: an ask answered close about another PR is no decision on this one" {
  adopt_closed adopt "Closing on ask othrPR."
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  refute_output --partial 'dropped'
}

@test "reap: an adopt item whose session rewrote its tags is still one by its from:, and the comment cannot end the row's id comment" {
  adopt_closed needs:cluster "Superseded by #3608 --> see <!-- x"
  run cmd_reap
  assert_output --partial 'dropped game: gm-7 (queue item fix-crash cancelled: PR o/game#12 closed unmerged by decision: Superseded by #3608 see x'
  ! grep -q 'see <!--\|#3608 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "the comment reached the row raw: $(cat "$NOTES_FIXTURE/rows.game.agent")"
}

# ar-9574: ar-9348, adopt-prs's row for BlackNBrownStudios/.dotfiles#5644, was promoted 10:10Z on a PR merged 06:40Z,
# so a session started only to record the merge.
@test "promote: a stranded-PR row whose PR is already merged closes as merged and starts no session; an open one promotes" {
  pr_item MERGED
  stranded_rows() {
    printf 'gm-%s\t- [ ] chore(review): land or close stranded PR o/game#12 <!-- id:gm-%s -->\n' 7 7 8 8 9 9 > "$NOTES_FIXTURE/rows.game.agent"
    printf "gm-6\t- [ ] fix(dispatch): the row 'land or close stranded PR o/game#12' reads wrong <!-- id:gm-6 -->\n" >> "$NOTES_FIXTURE/rows.game.agent"
  }
  stranded_rows
  run cmd_promote --project game --agent --row gm-7
  assert_failure
  assert_output --partial 'closed game: gm-7 (PR o/game#12 already merged, nothing to promote)'
  grep -qF -- '- [x] chore(review): land or close stranded PR o/game#12 <!-- id:gm-7' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -qF -- "--proof pr:o/game#12 commit:${OID:0:12}" "$NOTES_FIXTURE/calls.log" || fail "row closed without the merge as proof"
  ! grep -q 'ptask.* start' "$NOTES_FIXTURE/calls.log" || fail "the row was started"
  [ -z "$(qitem queued gm-7)" ] && [ -z "$(qitem running gm-7)" ] || fail "an item was filed for a merged PR"
  # NEGATIVE CONTROLS, each promoting as before: a row that only quotes the phrase, a merge commit not on main, a
  # PR that cannot be read, a PR still open.
  run cmd_promote --project game --agent --row gm-6
  assert_output --partial 'queued game: gm-6'
  printf 'MERGED 0123456789abcdef0123456789abcdef01234567\n' > "$NOTES_FIXTURE/pr.state"
  run cmd_promote --project game --agent --row gm-8
  assert_output --partial 'queued game: gm-8'
  : > "$NOTES_FIXTURE/pr.state"
  run cmd_promote --project game --agent --row gm-9
  assert_output --partial 'queued game: gm-9'
  printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.state"
  stranded_rows
  run cmd_promote --project game --agent --row gm-7
  assert_success
  assert_output --partial 'queued game: gm-7'
  for k in 6 7 8 9; do [ -n "$(qitem queued gm-$k)" ] || fail "gm-$k was not promoted"; done
}
