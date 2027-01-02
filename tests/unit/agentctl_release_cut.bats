#!/usr/bin/env bats
# agentctl-release-cut: the open sprint decides the cut (stages.md "Release windows", Cut). The
# board, the stats and GitHub are stubs: `notes` serves fixture JSON, `gh` serves canned API
# answers through the real jq (as gh --jq does) and logs each dispatch, and a Forgejo case serves its API
# through an SO_CURL stub, so no test reaches a forge.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  BIN="$REPO_ROOT/.local/bin/agentctl-release-cut"
  F="$SANDBOX/fx"
  mkdir -p "$F"
  unset RELEASE_CUT_STATE
  export AGENTCTL_INBOX="$SANDBOX/state" FX="$F" RELEASE_CUT_CONF="$F/conf.json" PROJECT_MAP_FILE="$F/map.json"
  unset AGENT_QUEUE_PROJECT_MAP
  # The fixture sprint is due 2026-11-20 22:00: a test that reads the real clock goes red once that passes.
  # A test that needs another time sets RELEASE_CUT_NOW on its own run.
  export RELEASE_CUT_NOW=2026-11-19T08:00
  unset AGENTCTL_NAME
  git init -q "$F/repo" && git -C "$F/repo" remote add origin git@github.com:acme/game.git
  # The registry: the game's checkout, and its artifactStore, a stub lister in its clone that serves
  # $FX/store.<run id> (its `ls` lines) and fails when $FX/store.fail exists; map_set edits a field.
  jq -n --arg r "$F/repo" '{paths: {($r): "game"}, trackers: {game: {artifactStore: ".github/actions/artifact/artifact.py"}}}' > "$F/map.json"
  mkdir -p "$F/repo/.github/actions/artifact"
  cat > "$F/repo/.github/actions/artifact/artifact.py" <<'PY'
import os, sys
a, fx = sys.argv[1:], os.environ["FX"]
if os.environ.get("GITHUB_REPOSITORY") != "acme/game" or os.path.exists(fx + "/store.fail"):
    sys.exit("artifact: store down")
p = fx + "/store." + a[a.index("--run") + 1]
print("".join(l for l in open(p) if l.startswith(a[1])) if a[0] == "ls" and os.path.exists(p) else "", end="")
PY
  printf 'tested-sha-ccc 5 2026-11-19T00:00:00Z 120\n' > "$F/store.5"
  cat > "$F/conf.json" <<'EOF'
{"_doc": "x", "game": {"cut_workflow": "cut.yml", "cut_hour": "22:00",
  "tests": {"workflow": "test.yml", "title": "Tests (all)"},
  "promote": {"deployment_suffix": "-steam-beta", "item": "promote {target} {tag} build {build}"}}}
EOF
  echo '[{"profile":"p","name":"game","epics":[{"id":"g-9","verified":false},{"id":"g-8","verified":true}]}]' > "$F/stats.json"
  echo 0 > "$F/tag"
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
case "$*" in
  "board --json") cat "$FX/board.json" ;;
  "projects --stats --json") [ -e "$FX/nostats" ] && exit 1; cat "$FX/stats.json" ;;
  "--profile p projects --version-of game") cat "$FX/ver" 2>/dev/null || echo v1.2.0 ;;
  # Opens the window: logs the call, fails with $FX/commit.fail, else the board becomes $FX/board.opened.
  "--profile p projects --commit game") echo "$*" >> "$FX/committed"
    [ -e "$FX/commit.fail" ] && { echo "error: game has no Version: line, so no open window" >&2; exit 1; }
    cp "$FX/board.opened" "$FX/board.json"; echo "game v1.2.0: 2 row(s) committed of capacity 3, due 2026-11-20" ;;
  # An owner-tagged project's ship row: logged to $FX/ptask, exit $FX/ptask.rc (default 4, to the outbox).
  "--profile p ptask game add"*) echo "$*" >> "$FX/ptask"; echo "Error: why notes said no" >&2; exit "$(cat "$FX/ptask.rc" 2>/dev/null || echo 4)" ;;
  *) exit 1 ;;
esac
EOF
  gh_script <<'EOF'
q=.; a=("$@")
for i in "${!a[@]}"; do [ "${a[$i]}" = --jq ] && q="${a[$((i + 1))]}"; done
case "$*" in
  "workflow run"*) echo "$*" >> "$FX/dispatched"; echo https://github.com/acme/game/actions/runs/99; exit 0 ;;
  *contents/config/ci/ci-budgets.json*) [ -e "$FX/budgets" ] || exit 1; cat "$FX/budgets"; exit 0 ;;
  # The version's tag, then $FX/gametags (a JSON array of the cut's game refs, v1.2.10 too).
  # $FX/defer.<what>: the wrapper defers that read (exit 75), as it does once the App's budget is spent.
  # $FX/refs.err: gh fails the read with that line on stderr (exit 1); with $FX/refs.once only the next one.
  # Each read is counted in $FX/refs.calls.
  *matching-refs/tags/*) echo x >> "$FX/refs.calls"; [ -e "$FX/defer.refs" ] && exit 75
    if [ -e "$FX/refs.err" ]; then cat "$FX/refs.err" >&2; [ ! -e "$FX/refs.once" ] || rm "$FX/refs.err"; exit 1; fi
    [ "$(cat "$FX/tag")" = 1 ] && j="$(jq -c '[{ref: "refs/tags/v1.2.0"}] + .' "$FX/gametags" 2>/dev/null || echo '[{"ref":"refs/tags/v1.2.0"}]')" || j='[]' ;;
  # An owner-tagged project on develop: main's version file ($FX/mainver) and the develop commits main lacks.
  *"contents/api/package.json?ref=main"*) [ -e "$FX/defer.version" ] && exit 75; cat "$FX/mainver"; exit ;;
  *"compare/main...develop?"*) [ -e "$FX/defer.compare" ] && exit 75; j="$(jq -Rsc '{commits: [splits("\\s+") | select(. != "") | {sha: .}]}' "$FX/unpromoted")" ;;
  # GitHub answers 404 for a commit the repo does not have ($FX/nocommit).
  *compare/*) [ -e "$FX/defer.compare" ] && exit 75; [ -e "$FX/nocommit" ] && { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    j="$(cat "$FX/compare" 2>/dev/null || echo '{"status":"behind"}')" ;;
  "run list"*cut.yml*) j="$(cat "$FX/cutruns" 2>/dev/null || echo '[]')" ;;
  "run list"*test.yml*) echo "$*" >> "$FX/runlist"; [ -e "$FX/defer.runs" ] && exit 75; [ -e "$FX/fail.runs" ] && exit 1; j='[{"databaseId":7,"displayTitle":"Tests (affected)","headSha":"bbb"},{"databaseId":5,"displayTitle":"Tests (all)","headSha":"aaa"}]' ;;
  # Each tag's deployments, newest first: the version's beta (41) behind a newer non-beta one, and
  # the dodge2 game's beta ($FX/dodgeid, default 42; a game name that ends in a digit).
  *"deployments?ref=v1.2.0&"*) j='[{"id":40,"environment":"steam"},{"id":41,"environment":"game-steam-beta","payload":{"build":"777"}}]' ;;
  *"deployments?ref=v1.2.0-dodge21&"*) j="[{\"id\":$(cat "$FX/dodgeid" 2>/dev/null || echo 42),\"environment\":\"dodge2-steam-beta\",\"payload\":{\"build\":\"888\"}}]" ;;
  *"deployments?"*) j='[]' ;;
  *deployments/41/statuses*) j="$(cat "$FX/deploy" 2>/dev/null || echo '[]')" ;;
  *deployments/4[23]/statuses*) j="$(cat "$FX/deploy2" 2>/dev/null || echo '[]')" ;;
  *) echo "gh stub: $*" >&2; exit 1 ;;
esac
jq -r "$q" <<<"$j"
EOF
  printf '#!/usr/bin/env bash\necho "$*" >> "$FX/queued"\nexit 5\n' > "$SANDBOX/bin/agent-queue"
  printf '#!/usr/bin/env bash\necho "$*" >> "$FX/paged"\n' > "$SANDBOX/bin/agent-notify"
  # The cut workflow's budget: 5 + 2 minutes, so a 21-minute (1260 s) wait on its run.
  echo '{"workflows":{"cut":{"jobs":{"cut":{"p90":5},"verify":{"p90":2}}}}}' > "$F/budgets"
  # gh-run-wait: logs the run it was asked to wait on, then exits with $FX/runend (default 0, a
  # success, which pushes the tag as the cut workflow does unless $FX/notag exists). --started (the
  # wait for a runner) logs to $FX/started and exits with $FX/queueend (default 0, the run started).
  cat > "$SANDBOX/bin/gh-run-wait" <<'EOF'
#!/usr/bin/env bash
[ "$1" != --started ] || { shift; echo "$GH_REPO $*" >> "$FX/started"; exit "$(cat "$FX/queueend" 2>/dev/null || echo 0)"; }
echo "$GH_REPO $*" >> "$FX/waited"
rc="$(cat "$FX/runend" 2>/dev/null || echo 0)"
[ "$rc" != 0 ] || [ -e "$FX/notag" ] || echo 1 > "$FX/tag"
exit "$rc"
EOF
  chmod +x "$SANDBOX/bin/notes" "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-notify" "$SANDBOX/bin/gh-run-wait"
}

# map_set FILTER: apply the jq FILTER to the fixture registry.
map_set() {
  jq "$1" "$F/map.json" > "$F/map.json.tmp" && mv "$F/map.json.tmp" "$F/map.json"
}

# with_gh_wrapper: the fleet's own gh wrapper (.local/bin/gh, the paced GitHub client) in front of the
# stub, as on the lease holder, so a transient error meets its retry. A shared read-only copy (sandbox_share_built), never a link into the
# repo (sandbox_stubs); a gh-app with no installation keeps every read on the stub's one token.
with_gh_wrapper() {
  local w="$SANDBOX/wrap"
  mkdir -p "$w"
  sandbox_share_built "$REPO_ROOT/.local/bin/gh" "$w/gh"
  printf '#!/usr/bin/env bash\nexit 2\n' > "$w/gh-app"
  chmod +x "$w/gh-app"
  export PATH="$w:$PATH" GH_REAL="$SANDBOX/bin/gh" GH_CALLS_DIR="$SANDBOX/gh-calls" GH_RETRY_BASE_S=0
}

# board CUT TASK...: the game's v1.2.0 sprint, due 2026-11-20, with `cut=` CUT (- for none) and
# each TASK as id:state[:priority[:commit[:i[:pr_repo]]]], `i` for a row that entered as an
# interrupt, pr_repo the owner/name its `pr:` names. CLOSED (default 0) is the count of the
# version's closed rows the window does not hold. The game is not a #prio/focus project, so
# `.sprints` is empty and only `.windows` holds its window: the cut never waits on a focus (ar-6978).
board() {
  local cut="$1" t id st pr cm it rp tasks=() ; shift
  for t in "$@"; do
    IFS=: read -r id st pr cm it rp <<<"$t"
    tasks+=("{\"id\":\"$id\",\"text\":\"row $id\",\"state\":\"$st\",\"interrupt\":$([ "$it" = i ] && echo true || echo false)${pr:+,\"priority\":\"$pr\"}${cm:+,\"commit\":\"$cm\"}${rp:+,\"pr_repo\":\"$rp\"}}")
  done
  local c=""; [ "$cut" = - ] || c="\"cut\":\"$cut\","
  printf '{"sprints":[],"windows":[{"profile":"p","project":"game","version":"v1.2.0","due":"2026-11-20","closed_uncommitted":%s,%s"tasks":[%s]}]}\n' \
    "${CLOSED:-0}" "$c" "$(IFS=,; echo "${tasks[*]}")" > "$F/board.json"
}

@test "past its cut time, a window with a plain open row cuts at the newest green full run's tested commit and names the carried row" {
  board 2026-11-20T21:59 g-1:done g-2:open g-3:doing:low
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc (on time: cut time 2026-11-20T21:59, carrying 2 open row(s))'
  assert_output --partial 'g-2 [open] row g-2'
  assert_equal "$(cat "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref main -f version=1.2.0 -f sha=ccc'
  # Once per green SHA: a later pass that sees no tag does not dispatch again.
  echo 0 > "$F/tag"
  RELEASE_CUT_NOW=2026-11-20T22:30 run "$BIN"
  assert_output --partial 'already dispatched at ccc'
  assert_equal "$(wc -l < "$F/dispatched")" 1
}

@test "a project with no window on the board gets its open version's window opened and cut in the same pass; a dry run opens none and a failed open cuts nothing (ar-9113)" {
  board 2026-11-20T21:59 g-1:done g-2:open
  mv "$F/board.json" "$F/board.opened"
  echo '{"sprints":[],"windows":[]}' > "$F/board.json"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN" --dry-run
  assert_success
  assert_output --partial 'game: no window on the board, would open its window, nothing to cut'
  [ ! -e "$F/committed" ]
  [ ! -e "$F/dispatched" ]
  touch "$F/commit.fail"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_failure 1
  assert_output --partial 'FAILED game: no window on the board, and notes projects --commit could not open one: error: game has no Version: line'
  [ ! -e "$F/dispatched" ]
  rm "$F/commit.fail"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'game: no window on the board, opened one: game v1.2.0: 2 row(s) committed'
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc'
  assert_equal "$(cat "$F/committed")" "$(printf '%s\n' '--profile p projects --commit game' '--profile p projects --commit game')"
}

@test "the tested commit is the store's tested-sha; a run with no pin is cut at its head, and a store that is not declared or cannot be read cuts nothing (ar-5734)" {
  board 2026-11-20T21:59 g-1:done g-2:open
  touch "$F/store.fail"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_output --partial 'artifact store ls tested-sha- --run 5 failed'
  assert_output --partial 'no green Tests (all) run on main to cut at'
  [ ! -e "$F/dispatched" ]
  rm "$F/store.fail"; map_set 'del(.trackers.game.artifactStore)'
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_output --partial 'game: declares no artifactStore'
  [ ! -e "$F/dispatched" ]
  map_set '.trackers.game.artifactStore = ".github/actions/artifact/artifact.py"'; : > "$F/store.5"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at aaa'
}

@test "a project tagged #dispatch/off gets no cut and no promotion, and the NOOP names it; an unreadable switch cuts nothing (ar-7063)" {
  board 2026-11-20T21:59 g-1:done g-2:open
  echo 1 > "$F/tag"
  echo '[{"state":"success"}]' > "$F/deploy"
  printf '#!/bin/sh\nprintf "finance\\tdispatch\\toff\\ngame\\tdispatch\\toff\\ngame\\tshare\\t30\\n"\n' > "$F/switches"
  chmod +x "$F/switches"
  DISPATCH_SWITCHES_CMD="$F/switches" RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'game: off (#dispatch/off), no cut and no promotion'
  assert [ ! -e "$F/dispatched" ]
  assert [ ! -e "$F/queued" ]
  # The environment wins over the pages, as in fleet-dispatch's dispatch_conf_load.
  DISPATCH_OFF_PROJECTS=game RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_output --partial 'game: off'
  assert [ ! -e "$F/dispatched" ]
  # A switch read that fails fails the pass, with one page, rather than cut a project that may be off.
  DISPATCH_SWITCHES_CMD=false RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_failure
  assert_output --partial 'FAILED cannot read the off switch'
  run grep -c "release-cut:offswitch" "$F/paged"
  assert_output 1
  assert [ ! -e "$F/dispatched" ]
  # NEGATIVE CONTROL: with the project back on (no tag), the same window cuts on time.
  echo 0 > "$F/tag"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0'
}

@test "a board with no .windows (a notes binary older than it) fails the pass loudly and cuts nothing, even with the window under .sprints (ar-6978)" {
  board 2026-11-20T21:59 g-1:done g-2:open
  jq -c '{sprints: .windows}' "$F/board.json" > "$F/board.old" && mv "$F/board.old" "$F/board.json"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_failure
  assert_output --partial 'FAILED notes board --json has no .windows'
  assert [ ! -e "$F/dispatched" ]
}

@test "a project registry that is absent or not valid JSON stalls the pass on that cause and cuts nothing, never failing each project as unmapped (ar-11373)" {
  board 2026-11-20T21:59 g-1:done
  # NEGATIVE CONTROL: with the registry readable, the same board cuts.
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert [ -e "$F/dispatched" ]
  rm -f "$F/dispatched"
  for bad in truncated absent; do
    if [ "$bad" = truncated ]; then printf '{"paths": {' > "$F/map.json"; else rm -f "$F/map.json"; fi
    RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
    assert_failure
    assert_output --partial "release-cut: the project registry $F/map.json is absent or not valid JSON; nothing done"
    refute_output --partial 'no GitHub origin'
    assert [ ! -e "$F/dispatched" ]
  done
}

@test "a board whose windows lack closed_uncommitted (a notes binary older than it) fails the pass and cuts nothing, never reading it as 0 (ar-8891)" {
  board 2026-11-20T21:59
  jq -c '.windows[] |= del(.closed_uncommitted)' "$F/board.json" > "$F/board.old" && mv "$F/board.old" "$F/board.json"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_failure
  assert_output --partial 'FAILED notes board --json has no .windows[].closed_uncommitted'
  assert [ ! -e "$F/dispatched" ]
}

@test "a window that committed no rows cuts on time when its version closed rows, never early, and never with none closed (ar-8891, black-dev v1.0.3)" {
  # No row committed and none closed in the version: nothing to cut, even past its time.
  board 2026-11-20T21:59
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: the window commits no rows, nothing to cut'
  [ ! -e "$F/dispatched" ]
  # Closed rows in the version, before its time: not ready, and no early cut on its first closed row.
  CLOSED=3 board 2026-11-20T21:59
  RELEASE_CUT_NOW=2026-11-20T21:58 run "$BIN"
  assert_success
  assert_output --partial 'not ready: the window commits no rows, 3 closed in the version; cuts at 2026-11-20T21:59'
  [ ! -e "$F/dispatched" ]
  # The same window past its time cuts.
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc (on time: cut time 2026-11-20T21:59, no row committed, 3 closed in the version)'
  assert_equal "$(cat "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref main -f version=1.2.0 -f sha=ccc'
}

@test "an open #urgent row holds no cut: past its time the window cuts and carries it" {
  board 2026-11-20T21:59 g-1:done g-2:open:urgent g-3:open
  RELEASE_CUT_NOW=2026-11-21T09:00 run "$BIN"
  assert_success
  assert_output --partial 'carrying 2 open row(s) (#urgent: g-2)'
  assert_output --partial 'g-2 [open]'
  assert [ -e "$F/dispatched" ]
  refute_output --partial 'held by'
  # NEGATIVE CONTROL: before its cut time the same open #urgent row leaves the window not ready.
  rm -f "$F/dispatched"
  RELEASE_CUT_NOW=2026-11-20T09:00 run "$BIN"
  assert_output --partial 'not ready: 2 of 3 committed rows open (#urgent: g-2)'
  [ ! -e "$F/dispatched" ]
}

@test "every committed row closed cuts early, before its time; an unverified epic row keeps it off until the cut time" {
  board - g-1:done g-8:done g-4:dropped g-5:deferred
  RELEASE_CUT_NOW=2026-11-19T08:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc (early: all 4 committed rows closed)'
  rm -f "$F/dispatched" && rm -rf "$AGENTCTL_INBOX"
  board - g-1:done g-9:done
  RELEASE_CUT_NOW=2026-11-19T08:00 run "$BIN"
  assert_output --partial 'epic(s) g-9 closed without proof of the outcome; cuts at 2026-11-20T22:00'
  [ ! -e "$F/dispatched" ]
}

@test "stats past the 128 KiB one-argument limit still hold an unverified epic's early cut (ar-7445)" {
  jq -c '. + [range(3000) | {profile: "p", name: "pad\(.)", epics: [{id: "pad-\(.)", verified: true}]}]' "$F/stats.json" > "$F/stats.big"
  mv "$F/stats.big" "$F/stats.json"
  [ "$(wc -c < "$F/stats.json")" -gt 131072 ]
  board - g-1:done g-9:done
  RELEASE_CUT_NOW=2026-11-19T08:00 run "$BIN"
  refute_output --partial 'Argument list too long'
  assert_output --partial 'epic(s) g-9 closed without proof of the outcome; cuts at 2026-11-20T22:00'
  [ ! -e "$F/dispatched" ]
}

@test "before its time with open rows it is not ready and names them (negative control: nothing dispatched)" {
  board - g-1:open g-2:done
  RELEASE_CUT_NOW=2026-11-20T21:59 run "$BIN"
  assert_success
  assert_output --partial 'not ready: 1 of 2 committed rows open; cuts at 2026-11-20T22:00'
  assert_output --partial 'g-1 [open] row g-1'
  [ ! -e "$F/dispatched" ]
}

@test "a tag already on origin is a no-op, and a cut run in flight is waited on only when this lane dispatched it" {
  board - g-1:done
  echo 1 > "$F/tag"
  run "$BIN"
  assert_output --partial 'tag already on origin, nothing to cut'
  [ ! -e "$F/waited" ]
  echo 0 > "$F/tag"
  echo '[{"status":"in_progress","databaseId":98}]' > "$F/cutruns"
  # Not this lane's dispatch of v1.2.0 (no mark): left alone.
  run "$BIN"
  assert_success
  assert_output --partial 'a cut.yml run is in flight'
  [ ! -e "$F/waited" ]
  # This lane dispatched v1.2.0 on an earlier pass: the run in flight is waited on.
  mkdir -p "$AGENTCTL_INBOX/cuts" && printf 'ccc\t2026-11-20T22:00\n' > "$AGENTCTL_INBOX/cuts/game@v1.2.0"
  run "$BIN"
  assert_success
  assert_output --partial 'the cut.yml run 98 for game v1.2.0 succeeded'
  assert_equal "$(cat "$F/waited")" 'acme/game 98 cut.yml game v1.2.0'
  [ ! -e "$F/dispatched" ]
}

@test "a dispatch waits on the run gh printed, bounded by 3x the cut workflow's budget" {
  board - g-1:done
  run "$BIN"
  assert_success
  assert_equal "$(cat "$F/waited")" 'acme/game 99 cut.yml game v1.2.0'
  assert_output --partial 'the cut.yml run 99 for game v1.2.0 succeeded; the roll follows its tag'
  # The run ends badly: the pass fails and pages under the same key the next pass would use.
  rm -rf "$AGENTCTL_INBOX" "$F/waited"
  echo 0 > "$F/tag"
  echo 1 > "$F/runend"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run 99 ended without success and made no tag'
  grep -qF -- '-d release-cut:cutfailed-game@v1.2.0' "$F/paged"
  # Still running when the wait ends (timeout's 124): a failure, and no high page.
  rm -rf "$AGENTCTL_INBOX" "$F/paged"
  echo 124 > "$F/runend"
  run "$BIN"
  assert_failure
  assert_output --partial 'still runs 21 min after this pass saw it start, 3 times its budget; the next pass waits on it'
  run grep -c -- "-p high" "$F/paged"; assert_output 0
  # A green run that left no tag for this version is not a cut.
  rm -rf "$AGENTCTL_INBOX"
  echo 0 > "$F/runend" && touch "$F/notag"
  run "$BIN"
  assert_failure
  assert_output --partial 'the cut.yml run 99 succeeded, but no v1.2.0 tag is on origin'
  # A project without tags_by files no ship row for it (pmp-497).
  [ ! -e "$F/ptask" ]
}

# owner_conf [KEYS]: the game as an owner-tagged project: its cut workflow is a
# dry run, so a passing run leaves no tag ($FX/notag). KEYS replace the tags_by and ship_command pair.
owner_conf() {
  local keys="${1:-\"tags_by\": \"owner\", \"ship_command\": \"./scripts/release/deploy.sh ship all\"}"
  printf '{"game": {"cut_workflow": "cut.yml", "cut_hour": "22:00", %s,\n  "tests": {"workflow": "test.yml", "title": "Tests (all)"}}}\n' "$keys" > "$F/conf.json"
  touch "$F/notag"
}

@test "an owner-tagged project's passing cut with no tag files one ship row with no fail or page; the next pass files none and cuts no newer sha; the owner's tag reads tagged (pmp-497)" {
  owner_conf
  board - g-1:done
  run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: the cut.yml run 99 passed and the owner pushes the tag; filed the ship row: ship game v1.2.0: ./scripts/release/deploy.sh ship all'
  refute_output --partial FAILED
  assert_equal "$(cat "$F/ptask")" '--profile p ptask game add ship game v1.2.0: ./scripts/release/deploy.sh ship all --origin release-cut --cause release-cut:ship:game@v1.2.0'
  run grep -c -- "-p high" "$F/paged"; assert_output 0
  # The cuts mark keeps the passed cut for release-state provenance (ar-11970): run 99, then `passed`.
  assert_equal "$(cut -f4- "$AGENTCTL_INBOX/cuts/game@v1.2.0")" $'99\tpassed'
  # A second pass, with a newer green commit that a keyless project would cut again at: no row, no dispatch.
  printf 'tested-sha-ddd 5 2026-11-19T06:00:00Z 120\n' > "$F/store.5"
  echo '[{"status":"completed","conclusion":"success"}]' > "$F/cutruns"
  run "$BIN"
  assert_success
  assert_output --partial "its ship row is filed, waiting on the owner's v1.2.0 tag"
  assert_equal "$(wc -l < "$F/ptask")" 1
  assert_equal "$(wc -l < "$F/dispatched")" 1
  run grep -c -- "-p high" "$F/paged"; assert_output 0
  # The owner pushes the tag: that pass reports it tagged, once, and the next is a plain no-op.
  echo 1 > "$F/tag"
  run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: the owner pushed its v1.2.0 tag; the roll follows it'
  # The record outlives the tag: tagged, never deleted, so the tag still reads flow later.
  assert_equal "$(cut -f4- "$AGENTCTL_INBOX/cuts/game@v1.2.0")" $'99\ttagged'
  run "$BIN"
  assert_success
  assert_output --partial 'tag already on origin, nothing to cut'
  assert_equal "$(wc -l < "$F/dispatched")" 1
  assert_equal "$(wc -l < "$F/ptask")" 1
}

@test "an owner-tagged cut that passed after its pass stopped waiting files the ship row on the next pass, not a second cut, and only for its own run; a failed run still fails and pages (pmp-497)" {
  owner_conf
  board - g-1:done
  echo 124 > "$F/runend"
  run "$BIN"
  assert_failure
  [ ! -e "$F/ptask" ]
  # The newest cut run passed, but it is not the run this lane dispatched for v1.2.0 (99): no row.
  echo '[{"status":"completed","conclusion":"success","databaseId":100}]' > "$F/cutruns"
  run "$BIN"
  assert_success
  assert_output --partial 'already dispatched at ccc and no tag came'
  [ ! -e "$F/ptask" ]
  # Run 99 itself passed: the row is filed, and the newer green commit is not cut.
  printf 'tested-sha-ddd 5 2026-11-19T06:00:00Z 120\n' > "$F/store.5"
  echo '[{"status":"completed","conclusion":"success","databaseId":99}]' > "$F/cutruns"
  run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: its cut run 99 passed and the owner pushes the tag; filed the ship row'
  assert_equal "$(wc -l < "$F/dispatched")" 1
  assert_equal "$(wc -l < "$F/ptask")" 1
  # A failed run is a failure whoever pushes the tag.
  rm -rf "$AGENTCTL_INBOX" "$F/ptask" "$F/paged" "$F/cutruns"
  echo 1 > "$F/runend"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run 99 ended without success and made no tag'
  grep -qF -- '-d release-cut:cutfailed-game@v1.2.0' "$F/paged"
  [ ! -e "$F/ptask" ]
}

# develop_owner: the owner-tagged game released from develop, whose release PR puts the version on main.
develop_owner() {
  map_set '.trackers.game.branch = "develop"'
  owner_conf '"tags_by": "owner", "ship_command": "ship", "version_file": "api/package.json"'
  jq -c '.game.tests = {"workflow": "test.yml", "tested": "head"}' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  echo '{"version":"1.1.9"}' > "$F/mainver"
  echo bbb > "$F/unpromoted"
}

@test "an owner-tagged project on develop is held, not cut or failed, until main holds the version, then cut at the newest green commit main has (ar-11373)" {
  develop_owner
  board - g-1:done
  # The mark of a cut sent before the hold: its run failed, which would fail every pass at that sha.
  mkdir -p "$AGENTCTL_INBOX/cuts" && printf 'aaa\t2026-11-19T07:00\t0\t98\n' > "$AGENTCTL_INBOX/cuts/game@v1.2.0"
  echo '[{"status":"completed","conclusion":"failure","databaseId":98}]' > "$F/cutruns"
  run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: ready to cut, but main is at 1.1.9: filed the row for its release PR from develop'
  refute_output --partial FAILED
  [ ! -e "$F/dispatched" ]
  assert_equal "$(cat "$F/ptask")" "--profile p ptask game add run(release): prepare game v1.2.0: open and land its release PR from develop to main, up to the owner's ship command; main is at 1.1.9 #size/s --owner agent --why release-needs --detail goal: main holds game v1.2.0, so release-cut can cut it --detail check: api/package.json on main reads 1.2.0 --origin release-cut --cause release-cut:prepare:game@v1.2.0"
  # The next pass still holds, and neither logs nor files again.
  run "$BIN"
  assert_success
  assert_output --partial 'main is at 1.1.9, waiting on the release PR'
  assert_equal "$(grep -c 'ready to cut' "$AGENTCTL_INBOX/activity.log")" 1
  assert_equal "$(wc -l < "$F/ptask")" 1
  [ ! -e "$F/dispatched" ]
  # The release PR merges, and develop is already a green commit (bbb) ahead: the cut goes at aaa.
  echo '{"version":"1.2.0"}' > "$F/mainver"
  run "$BIN"
  assert_success
  assert_equal "$(cat "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref develop -f version=1.2.0 -f sha=aaa'
  assert_output --partial 'filed the ship row: ship game v1.2.0: ship'
}

@test "an early or patch cut of an owner-tagged project waits until main has the rows it is made for; at its cut time none hold it (ar-11373)" {
  develop_owner
  echo '{"version":"1.2.0"}' > "$F/mainver"
  echo bbb2222bbb > "$F/unpromoted"
  board - g-1:done::aaa1111 g-2:done::bbb2222
  run "$BIN"
  assert_success
  assert_output --partial 'game v1.2.0: ready to cut, but main lacks g-2: filed the row'
  # Main already reads v1.2.0 here, so the row's check names the commits, not the version.
  grep -qF -- '--detail check: main has the commits of g-2 --origin' "$F/ptask"
  board - g-1:open g-5:done:urgent:bbb2222:i
  echo '{"status":"ahead"}' > "$F/compare"
  run "$BIN"
  assert_success
  assert_output --partial 'ready to cut, but main lacks g-5'
  [ ! -e "$F/dispatched" ]
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at bbb'
}

@test "main past an owner-tagged project's open version fails: no wait mends it (ar-11373)" {
  develop_owner
  board - g-1:done
  echo '{"version":"1.10.0"}' > "$F/mainver"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: main is already at 1.10.0, past the open version'
  [ ! -e "$F/ptask" ]
}

@test "a head-tested green run is a push run, never a release PR's check, and with none main has the failure says so (ar-11373)" {
  develop_owner
  board - g-1:done
  echo '{"version":"1.2.0"}' > "$F/mainver"
  printf 'bbb\naaa\n' > "$F/unpromoted"
  run "$BIN"
  assert_failure
  assert_output --partial 'no green test.yml run on develop to cut at among the commits main has'
  grep -q 'a new release PR brings it one' "$F/paged"
  grep -q -- '--event push' "$F/runlist"
}

@test "whether main holds an owner-tagged version is never guessed: no version_file or no version in it fails, a deferred read is DEFERRED, a dry run writes nothing (ar-11373)" {
  develop_owner
  board - g-1:done
  run "$BIN" --dry-run
  assert_success
  assert_output --partial 'main is at 1.1.9, waiting on the release PR'
  [ ! -e "$AGENTCTL_INBOX" ]
  [ ! -e "$F/paged" ]
  touch "$F/defer.version"
  run "$BIN"
  assert_output --partial 'DEFERRED game v1.2.0: cannot read the version in api/package.json'
  rm "$F/defer.version"
  echo '{"version":"1.2.0"}' > "$F/mainver"; touch "$F/defer.compare"
  run "$BIN"
  assert_output --partial 'DEFERRED game v1.2.0: cannot list the develop commits main lacks'
  rm "$F/defer.compare"
  echo '{}' > "$F/mainver"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: cannot read the version in api/package.json'
  jq -c 'del(.game.version_file)' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  run "$BIN"
  assert_failure
  assert_output --partial 'but no version_file, so whether main holds it is unknown'
  [ ! -e "$F/dispatched" ]
}

@test "a board past a pipe's size is read with no temp file: a full disk is no old notes binary, and an unreadable field is not one either (ar-11373)" {
  board - g-1:done
  jq -c '.pad = ("x" * 200000)' "$F/board.json" > "$F/b" && mv "$F/b" "$F/board.json"
  # A full /tmp: with SIGXFSZ ignored, a file past 40 KB fails its write, as bash's here-string file did.
  run bash -c 'trap "" XFSZ; ulimit -f 40; exec "$1" --dry-run' _ "$BIN"
  assert_success
  refute_output --partial 'cannot create temp file'
  assert_output --partial 'would dispatch cut.yml'
  echo '{"windows":[5]}' > "$F/board.json"
  run "$BIN"
  assert_failure
  assert_output --partial 'cannot read .windows[].closed_uncommitted from notes board --json (jq exit 5)'
  refute_output --partial 'predates it'
}

@test "tags_by owner with no ship_command, a tags_by that is not owner, or a ship row notes refuses fails the pass (pmp-497)" {
  owner_conf '"tags_by": "owner"'
  board - g-1:done
  run "$BIN"
  assert_failure
  assert_output --partial 'its config has tags_by owner and no ship_command, so no ship row is filed'
  [ ! -e "$F/ptask" ]
  rm -rf "$AGENTCTL_INBOX" "$F/dispatched"
  owner_conf '"tags_by": "workflow"'
  run "$BIN"
  assert_failure
  assert_output --partial "FAILED game: tags_by 'workflow' is not \"owner\""
  [ ! -e "$F/dispatched" ]
  owner_conf
  echo 1 > "$F/ptask.rc"
  run "$BIN"
  assert_failure
  assert_output --partial 'notes ptask add of its ship row failed (exit 1: Error: why notes said no)'
  # NEGATIVE CONTROL: no row filed, so no passed record either.
  assert_equal "$(cut -f5 "$AGENTCTL_INBOX/cuts/game@v1.2.0")" ""
}

@test "the budget clock starts when the cut run leaves the queue: a long wait for a runner is no FAILED, a run past its budget once started is (ar-8613)" {
  board - g-1:done
  # timeout logs its bound and the gh-run-wait it wraps (not the store's lister), then runs the real one.
  printf '#!/usr/bin/env bash\ncase "$*" in *gh-run-wait*) echo "$*" >> "$FX/bounds" ;; esac\nexec %q "$@"\n' "$(command -v timeout)" > "$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  # Queued past the 1260 s cutwait, then done inside it: the queue wait is bounded by what
  # STEP_TIMEOUT=3600 leaves after the 300 s headroom and the cutwait, the run itself by the cutwait.
  STEP_TIMEOUT=3600 run "$BIN"
  assert_success
  refute_output --partial FAILED
  assert_output --partial 'the cut.yml run 99 for game v1.2.0 succeeded; the roll follows its tag'
  assert_equal "$(cat "$F/started")" 'acme/game 99 cut.yml game v1.2.0'
  assert_equal "$(cat "$F/waited")" 'acme/game 99 cut.yml game v1.2.0'
  run sed -E '1s/ [0-9]+ gh-run-wait/ N gh-run-wait/' "$F/bounds"
  assert_output -- $'-k 30 N gh-run-wait --started 99 cut.yml game v1.2.0\n-k 30 1260 gh-run-wait 99 cut.yml game v1.2.0'
  q="$(awk 'NR == 1 { print $3 }' "$F/bounds")"
  assert [ "$q" -gt 1260 ]
  assert [ "$q" -le 2040 ]
  grep -q 'succeeded; the roll follows its tag' "$AGENTCTL_INBOX/activity.log"
  # Still queued at that bound (timeout's 124): a plain line, no FAILED and no page, so no STALLED;
  # the run itself is never waited on, and the next pass waits on it in flight.
  rm -rf "$AGENTCTL_INBOX" "$F/started" "$F/waited" "$F/paged" "$F/dispatched"
  echo 0 > "$F/tag"; echo 124 > "$F/queueend"
  STEP_TIMEOUT=3600 run "$BIN"
  assert_success
  refute_output --partial FAILED
  assert_output --partial 'game v1.2.0: the cut.yml run 99 still queued after 0 min, waiting for a runner; the next pass waits on it'
  [ ! -e "$F/waited" ]
  run grep -c -- "-p high" "$F/paged"; assert_output 0
  # The next pass finds the same run still queued: a dead runner pool reads FAILED (STALLED), not silence.
  echo '[{"status":"queued","databaseId":99}]' > "$F/cutruns"
  STEP_TIMEOUT=3600 run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run 99 is still queued, waiting for a runner, on 2 passes in a row'
  # Once it starts, the count clears and the run is waited on as usual.
  rm "$F/queueend"
  STEP_TIMEOUT=3600 run "$BIN"
  assert_success
  assert_output --partial 'the cut.yml run 99 for game v1.2.0 succeeded'
  [ ! -e "$AGENTCTL_INBOX/queued/game@v1.2.0" ]
  rm "$F/cutruns"
  # STEP_TIMEOUT tight enough that the cutwait barely fits: the queue wait is QUEUE_FLOOR's one read.
  rm -rf "$AGENTCTL_INBOX" "$F/bounds"; echo 0 > "$F/tag"
  STEP_TIMEOUT=1600 run "$BIN"
  assert_success
  assert_equal "$(head -n 1 "$F/bounds")" '-k 30 60 gh-run-wait --started 99 cut.yml game v1.2.0'
  # With no STEP_TIMEOUT the queue wait has no timeout of its own (gh-run-wait's guard bounds it).
  rm -rf "$AGENTCTL_INBOX" "$F/bounds" "$F/started"; echo 0 > "$F/tag"
  run "$BIN"
  assert_success
  assert_equal "$(cat "$F/bounds")" '-k 30 1260 gh-run-wait 99 cut.yml game v1.2.0'
  assert_equal "$(cat "$F/started")" 'acme/game 99 cut.yml game v1.2.0'
  # NEGATIVE CONTROL: started, then past the cutwait (124 from the run's own wait) still FAILs.
  rm -rf "$AGENTCTL_INBOX"
  echo 0 > "$F/tag"; echo 124 > "$F/runend"
  STEP_TIMEOUT=3600 run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run 99 still runs 21 min after this pass saw it start'
}

@test "no budget row, or a wait past STEP_TIMEOUT, refuses the dispatch; a dry run names the missing row" {
  board - g-1:done
  STEP_TIMEOUT=1500 run "$BIN"
  assert_failure
  assert_output --partial 'takes up to 1260s, more than the'
  assert_output --partial 'STEP_TIMEOUT=1500s leaves after 300s headroom'
  grep -qF -- '-d release-cut:nofit-game@v1.2.0' "$F/paged"
  [ ! -e "$F/dispatched" ]
  rm "$F/budgets"
  run "$BIN" --dry-run
  assert_success
  assert_output --partial 'would dispatch cut.yml on acme/game at main: tag v1.2.0, version=1.2.0 sha=ccc, then wait ?s on it'
  assert_output --partial '; no cut.yml budget in acme/game config/ci/ci-budgets.json'
  run "$BIN"
  assert_failure
  assert_output --partial 'has no cut.yml budget in config/ci/ci-budgets.json on main'
  grep -qF -- '-d release-cut:nobudget-game@v1.2.0' "$F/paged"
  [ ! -e "$F/dispatched" ]
  # NEGATIVE CONTROL: the row back and a STEP_TIMEOUT the wait fits, it dispatches.
  echo '{"workflows":{"cut":{"jobs":{"cut":{"p90":7}}}}}' > "$F/budgets"
  STEP_TIMEOUT=1600 run "$BIN"
  assert_success
  assert [ -e "$F/dispatched" ]
}

@test "--dry-run prints the dispatch and writes nothing" {
  board - g-1:done
  run "$BIN" --dry-run
  assert_success
  assert_output --partial 'would dispatch cut.yml on acme/game at main: tag v1.2.0, version=1.2.0 sha=ccc, then wait 1260s on it (early'
  [ ! -e "$F/dispatched" ]
  [ ! -e "$AGENTCTL_INBOX" ]
}

@test "a project on another branch with a tag prefix and head-tested runs (binks, bk-316) cuts <prefix>v<ver> at that branch's newest green run of any title" {
  board - g-1:done
  # binks: develop is its project-map branch, ci.yml push runs test their own head, binks-v<ver> tags.
  map_set '.trackers.game.branch = "develop"'
  jq -c '.game.tag_prefix = "binks-" | .game.tests = {"workflow": "test.yml", "tested": "head"}' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  # The bare v1.2.0 is on origin; binks-v1.2.0 is not, so it is still due.
  echo 1 > "$F/tag"
  run "$BIN" --dry-run
  assert_success
  assert_output --partial 'would dispatch cut.yml on acme/game at develop: tag binks-v1.2.0, version=1.2.0 sha=bbb, then wait 1260s'
  refute_output --partial 'artifactStore'
  # NEGATIVE CONTROL: without the prefix, v1.2.0 reads as cut already.
  jq -c 'del(.game.tag_prefix)' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  run "$BIN" --dry-run
  refute_output --partial 'would dispatch'
  echo 0 > "$F/tag"
  jq -c '.game.tag_prefix = "binks-"' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  run "$BIN"
  assert_equal "$(cat "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref develop -f version=1.2.0 -f sha=bbb'
}

@test "after the tag's beta deployment succeeds, the promotion item is filed once" {
  board - g-1:done
  run "$BIN"
  echo 1 > "$F/tag"
  run "$BIN"
  [ ! -e "$F/queued" ]
  echo '[{"state":"success"}]' > "$F/deploy"
  run "$BIN"
  assert_output --partial 'filed game v1.2.0 promotion: promote game v1.2.0 build 777'
  run "$BIN"
  assert_equal "$(wc -l < "$F/queued")" 1
  assert_equal "$(cat "$F/queued")" 'add --project game --from auto:release-cut --slug steam-default-game-v1.2.0 --priority high promote game v1.2.0 build 777'
}

@test "a dispatched cut run that failed with no tag fails the pass and pages once under its key" {
  board - g-1:done
  echo 124 > "$F/runend"
  run "$BIN"
  echo '[{"status":"completed","conclusion":"failure"}]' > "$F/cutruns"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run dispatched at ccc ended failure with no tag'
  assert_equal "$(wc -l < "$F/dispatched")" 1
  grep -qF -- '-d release-cut:cutfailed-game@v1.2.0' "$F/paged"
}

@test "a failed cut is sent again at the same commit once main changes what the cut reads, and only then (v0.5.5)" {
  board - g-1:done
  jq '.game.cut_inputs = ["scripts/"]' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  echo 1 > "$F/runend"
  run "$BIN"
  assert_failure
  echo '[{"status":"completed","conclusion":"failure","headSha":"h1"}]' > "$F/cutruns"
  # NEGATIVE CONTROL: main changed nothing the cut reads since the failed run, so no retry.
  echo '{"files":[{"filename":"README.md"},{"filename":"src/scripts/x.sh"}]}' > "$F/compare"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run dispatched at ccc ended failure with no tag'
  assert_equal "$(wc -l < "$F/dispatched")" 1
  # A fix to the workflow file, or under a cut_inputs prefix, sends it again at the same commit.
  for f in .github/workflows/cut.yml scripts/release/gate.sh; do
    echo 0 > "$F/runend"; echo 0 > "$F/tag"
    printf '{"files":[{"filename":"README.md"},{"filename":"%s"}]}\n' "$f" > "$F/compare"
    run "$BIN"
    assert_success
    assert_output --partial "main changed $f since that run, so the cut is sent again at ccc"
    assert_output --partial 'the cut.yml run 99 for game v1.2.0 succeeded'
    assert_equal "$(tail -n 1 "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref main -f version=1.2.0 -f sha=ccc'
  done
  assert_equal "$(wc -l < "$F/dispatched")" 3
  # Bounded: past CUT_RESENDS (2) re-sends at one commit, a further change pages and waits instead.
  echo 1 > "$F/runend"; echo 0 > "$F/tag"
  echo '{"files":[{"filename":"scripts/other.sh"}]}' > "$F/compare"
  run "$BIN"
  assert_failure
  assert_output --partial 'already sent again 2 time(s) at ccc'
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run dispatched at ccc ended failure with no tag'
  assert_equal "$(wc -l < "$F/dispatched")" 3
}

@test "a compare GitHub cannot answer, or a config with no cut_inputs, keeps a failed cut on its old wait" {
  board - g-1:done
  echo 1 > "$F/runend"
  run "$BIN"
  echo '[{"status":"completed","conclusion":"failure","headSha":"h1"}]' > "$F/cutruns"
  # A compare gh deferred (exit 75, the App's budget spent) holds the pass: no FAILED, no cutfailed page.
  touch "$F/defer.compare"; rm -f "$F/paged"
  run "$BIN"
  assert_equal "$status" 75
  assert_output --partial 'DEFERRED game v1.2.0: cannot compare main since the failed cut.yml run'
  refute_output --partial 'FAILED'
  [ ! -s "$F/paged" ]
  rm "$F/defer.compare"
  touch "$F/nocommit"
  run "$BIN"
  assert_failure
  assert_output --partial 'cannot compare acme/game h1...main, so no re-send'
  assert_output --partial 'ended failure with no tag'
  grep -qF -- '-d release-cut:cutfailed-game@v1.2.0' "$F/paged"
  # No cut_inputs: a script change is no re-send, a change to the workflow file still is.
  rm "$F/nocommit"
  echo '{"files":[{"filename":"scripts/release/gate.sh"}]}' > "$F/compare"
  run "$BIN"
  assert_failure
  assert_equal "$(wc -l < "$F/dispatched")" 1
  echo '{"files":[{"filename":".github/workflows/cut.yml"}]}' > "$F/compare"
  echo 0 > "$F/runend"
  run "$BIN"
  assert_success
  assert_equal "$(wc -l < "$F/dispatched")" 2
}

@test "no stats, no early cut: the pass fails instead of skipping the epic check" {
  board - g-1:done g-9:done
  touch "$F/nostats"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED notes projects --stats --json gave no stats'
  [ ! -e "$F/dispatched" ]
}

@test "stats jq cannot read (an entry that is not an object) fail that project's cut instead of reading as no unverified epic (ar-7445)" {
  echo '[5]' > "$F/stats.json"
  board - g-1:done g-9:done
  RELEASE_CUT_NOW=2026-11-19T08:00 run "$BIN"
  assert_failure
  assert_output --partial "FAILED game v1.2.0: cannot read its epics' proof from the stats, so no early cut"
  [ ! -e "$F/dispatched" ]
}

@test "0.0.0 is never cut; --dry-run counts after the project name; a date-only cut= is cut at cut_hour" {
  board - g-1:done
  echo v0.0.0-test > "$F/ver"
  sed -i 's/"v1.2.0"/"v0.0.0-test"/' "$F/board.json"
  run "$BIN"
  assert_failure
  assert_output --partial "0.0.0 is the cut workflow's proof version"
  rm "$F/ver"
  board - g-1:done
  run "$BIN" game --dry-run
  assert_output --partial 'would dispatch cut.yml'
  [ ! -e "$F/dispatched" ]
  board 2026-11-20 g-1:open
  RELEASE_CUT_NOW=2026-11-20T21:00 run "$BIN"
  assert_output --partial 'cuts at 2026-11-20T22:00'
}

@test "a closed #urgent interrupt whose merge commit a green full run contains cuts a patch before the cut time, carrying the open rows" {
  board - g-1:open g-5:done:urgent:abc1234:i
  echo '{"status":"ahead"}' > "$F/compare"
  run "$BIN"
  assert_success
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc (patch: #urgent fix(es) g-5 on a green full run, carrying 1 open row(s))'
  assert_output --partial 'g-1 [open] row g-1'
  assert_equal "$(cat "$F/dispatched")" 'workflow run cut.yml -R acme/game --ref main -f version=1.2.0 -f sha=ccc'
}

@test "an #urgent fix whose PR landed in another repo is no patch fix: no compare, and the cut on time goes ahead (ucp-2745)" {
  # The fix is a dotfiles merge on a game row; GitHub has no such commit in acme/game.
  : > "$F/nocommit"
  board 2026-11-20T21:59 g-1:open g-5:done:urgent:14e31f820667:i:Owner/tools
  RELEASE_CUT_NOW=2026-11-21T09:00 run "$BIN"
  assert_success
  refute_output --partial 'FAILED'
  assert_output --partial 'dispatched cut.yml for game v1.2.0 at ccc (on time: cut time 2026-11-20T21:59, carrying 1 open row(s))'
  # A short-name marker for another repo is skipped the same way.
  board 2026-11-20T21:59 g-1:open g-5:done:urgent:14e31f820667:i:tools
  RELEASE_CUT_NOW=2026-11-21T09:00 run "$BIN"
  refute_output --partial 'FAILED'
  # NEGATIVE CONTROL: the same row with its PR in the cut repo (any case, any owner, or its short
  # name) is a fix, and a commit GitHub cannot find there still fails the pass.
  for rp in ACME/Game other-owner/game game; do
    rm -f "$F/dispatched" && rm -rf "$AGENTCTL_INBOX"
    board 2026-11-20T21:59 g-1:open g-5:done:urgent:14e31f820667:i:$rp
    RELEASE_CUT_NOW=2026-11-21T09:00 run "$BIN"
    assert_output --partial 'FAILED game v1.2.0: cannot compare #urgent fix g-5 (14e31f820667) with green ccc'
  done
}

@test "no patch cut while the #urgent fix is not in a green run, for a plain or committed closed row, or while an #urgent row is open (negative controls)" {
  # The fix landed, but the newest green full run is behind it: it waits, naming the commit.
  board - g-1:open g-5:done:urgent:abc1234:i
  run "$BIN"
  assert_success
  assert_output --partial 'g-5 landed, waiting for a green full run that contains abc1234'
  assert_output --partial 'not ready: 1 of 2 committed rows open'
  echo '{"status":"ahead"}' > "$F/compare"
  # A closed interrupt that is not #urgent, and an #urgent row the snapshot committed, are not fixes.
  board - g-1:open g-5:done:high:abc1234:i g-6:done:urgent:abc1234
  run "$BIN"
  assert_output --partial 'not ready: 1 of 3 committed rows open'
  # An open #urgent row still holds: the patch ships every #urgent fix at once.
  board - g-1:open:urgent g-5:done:urgent:abc1234:i
  run "$BIN"
  assert_output --partial 'not ready: 1 of 2 committed rows open (#urgent: g-1)'
  [ ! -e "$F/dispatched" ]
}

@test "each target of the cut is promoted on its own beta proof; each failed beta deployment files no default and is logged not shipped once" {
  board - g-1:done
  echo '[{"ref":"refs/tags/v1.2.0-dodge21"},{"ref":"refs/tags/v1.2.10"}]' > "$F/gametags"
  run "$BIN"
  echo '[{"state":"success"}]' > "$F/deploy"
  echo '[{"state":"failure"}]' > "$F/deploy2"
  run "$BIN"
  assert_success
  assert_output --partial 'filed game v1.2.0 promotion: promote game v1.2.0 build 777'
  assert_output --partial 'v1.2.0-dodge21: the dodge2-steam-beta deployment 42 ended failure: dodge2 is not shipped on v1.2.0, and no default promotion is filed'
  run "$BIN"
  assert_equal "$(wc -l < "$F/queued")" 1
  assert_equal "$(grep -c 'dodge2 is not shipped' "$AGENTCTL_INBOX/activity.log")" 1
  # A rerun that fails again is a new deployment, logged once too.
  echo 43 > "$F/dodgeid"
  run "$BIN"
  assert_output --partial 'deployment 43 ended failure'
  # A rerun of the failed leg that goes green promotes it.
  echo '[{"state":"success"}]' > "$F/deploy2"
  run "$BIN"
  assert_output --partial 'filed game v1.2.0-dodge21 promotion: promote dodge2 v1.2.0-dodge21 build 888'
  assert_equal "$(wc -l < "$F/queued")" 2
  # NEGATIVE CONTROL: v1.2.10 shares the prefix but is another version, never a target of v1.2.0.
  ! grep -q 'v1.2.10' "$F/queued"
}

@test "a newer cut that made no tag does not hide the last tagged one from promotion; a tag list GitHub cannot give fails the pass" {
  board - g-1:done
  run "$BIN"
  mkdir -p "$AGENTCTL_INBOX/cuts" && printf 'ddd\t2026-11-27T22:00\n' > "$AGENTCTL_INBOX/cuts/game@v1.3.0"
  echo '[{"state":"success"}]' > "$F/deploy"
  echo 'gh: Not Found (HTTP 404)' > "$F/refs.err"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.3.0: cannot list its tags on acme/game, so no promotion is checked; the forge said: gh: Not Found (HTTP 404)'
  [ ! -e "$F/queued" ]
  rm "$F/refs.err"
  run "$BIN"
  assert_success
  assert_output --partial 'filed game v1.2.0 promotion'
}

@test "through the gh wrapper a tag list that fails once with a 502 or a network error is read again and promotes; a 404 fails at once and names it (ar-8614)" {
  board - g-1:done
  run "$BIN"
  echo '[{"state":"success"}]' > "$F/deploy"
  # The open version has no window, so the promotion's tag list is the pass's first tag read.
  echo v9.9.9 > "$F/ver"
  with_gh_wrapper
  echo 'gh: Server Error (HTTP 502)' > "$F/refs.err"; touch "$F/refs.once"; rm -f "$F/refs.calls"
  run "$BIN"
  assert_success
  refute_output --partial FAILED
  assert_output --partial 'filed game v1.2.0 promotion'
  assert_equal "$(wc -l < "$F/refs.calls")" 2
  rm -f "$AGENTCTL_INBOX/promoted/game@v1.2.0" "$F/refs.calls" "$F/queued"
  echo 'Get "https://api.github.com/repos/acme/game/git/matching-refs/tags/v1.2.0": dial tcp: lookup api.github.com: i/o timeout' > "$F/refs.err"
  run "$BIN"
  assert_success
  refute_output --partial FAILED
  assert_output --partial 'filed game v1.2.0 promotion'
  assert_equal "$(wc -l < "$F/refs.calls")" 2
  # NEGATIVE CONTROL: a 404 is not transient: one read, and the FAILED line carries gh's message.
  rm -f "$AGENTCTL_INBOX/promoted/game@v1.2.0" "$F/refs.calls" "$F/queued" "$F/refs.once"
  echo 'gh: Not Found (HTTP 404)' > "$F/refs.err"
  run "$BIN"
  assert_failure 1
  assert_output --partial 'FAILED game v1.2.0: cannot list its tags on acme/game, so no promotion is checked; the forge said: gh: Not Found (HTTP 404)'
  assert_equal "$(wc -l < "$F/refs.calls")" 1
  [ ! -e "$F/queued" ]
}

@test "a tag GitHub cannot read names gh's error: before a dispatch, and after a cut run succeeded (ar-8614)" {
  board - g-1:done
  echo 'gh: Server Error (HTTP 502)' > "$F/refs.err"
  run "$BIN"
  assert_failure 1
  assert_output --partial 'FAILED game v1.2.0: cannot ask GitHub whether tag v1.2.0 exists; the forge said: gh: Server Error (HTTP 502)'
  [ ! -e "$F/dispatched" ]
  # The read before the dispatch answers; the one after the cut run fails.
  rm "$F/refs.err"
  printf '%s\n' '#!/usr/bin/env bash' 'echo "gh: Server Error (HTTP 503)" > "$FX/refs.err"' 'exit 0' > "$SANDBOX/bin/gh-run-wait"
  run "$BIN"
  assert_failure 1
  assert_output --partial 'the cut.yml run 99 succeeded, but whether its v1.2.0 tag is on origin cannot be read'
  assert_output --partial 'the forge said: gh: Server Error (HTTP 503)'
}

@test "a gh read the wrapper deferred (exit 75, the App's budget spent) holds the pass BLOCKED, exit 75, with no page and no FAILED (ar-7445)" {
  board - g-1:done
  run "$BIN"
  mkdir -p "$AGENTCTL_INBOX/cuts" && printf 'ddd\t2026-11-27T22:00\n' > "$AGENTCTL_INBOX/cuts/game@v1.3.0"
  echo '[{"state":"success"}]' > "$F/deploy"
  touch "$F/defer.refs"
  run "$BIN"
  assert_equal "$status" 75
  assert_output --partial 'DEFERRED game v1.3.0: cannot list its tags on acme/game'
  refute_output --partial 'FAILED'
  [ ! -e "$F/queued" ]
  rm "$F/defer.refs"
  # On time with no green run read: a deferred run list waits, and the nogreen page is not sent.
  board 2026-11-20T21:59 g-1:done g-2:open
  echo 0 > "$F/tag"; rm -f "$F/paged" "$F/dispatched"
  touch "$F/defer.runs"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_equal "$status" 75
  assert_output --partial 'DEFERRED game v1.2.0: no green Tests (all) run on main to cut at'
  [ ! -e "$F/paged" ]
  [ ! -e "$F/dispatched" ]
  # A dispatched run gh-run-wait cannot read because gh deferred it: a hold, the run waited on next pass.
  rm -f "$F/defer.runs" "$AGENTCTL_INBOX/cuts/game@v1.2.0"
  echo 75 > "$F/runend"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_equal "$status" 75
  assert_output --partial 'DEFERRED game v1.2.0: cannot read the cut.yml run 99'
  ! grep -qs cutfailed "$F/paged"
  # NEGATIVE CONTROL: the green-run read failing outright (exit 1) is FAILED, exit 1, and pages.
  rm -f "$F/runend" "$F/dispatched" "$AGENTCTL_INBOX/cuts/game@v1.2.0"
  touch "$F/fail.runs"
  RELEASE_CUT_NOW=2026-11-20T22:00 run "$BIN"
  assert_failure 1
  assert_output --partial 'FAILED game v1.2.0: no green Tests (all) run on main to cut at'
  grep -q 'nogreen-game@v1.2.0' "$F/paged"
}

@test "a project whose checkout lands on Forgejo is cut through its API: the green run, the dispatch's run_number, the wait to its tag, a re-send; promote is skipped (ar-8699)" {
  git -C "$F/repo" remote set-url origin https://git.example.test/o/game.git
  cat > "$F/conf.json" <<'JSON'
{"game": {"cut_workflow": "cut.yml", "cut_hour": "22:00", "tests": {"workflow": "ci.yml", "tested": "head"},
  "promote": {"deployment_suffix": "-steam-beta", "item": "promote {target} {tag} build {build}"}}}
JSON
  # The Forgejo API through SO_CURL: each URL is logged; a dispatch logs its body and answers its run.
  cat > "$SANDBOX/bin/curl-fj" <<'SH'
#!/usr/bin/env bash
a=("$@"); url="${a[-1]}"; d=""
for i in "${!a[@]}"; do [ "${a[$i]}" = -d ] && d="${a[$((i + 1))]}"; done
echo "$url" >> "$FX/fj.urls"
case "$url" in
  */tags/v1.2.0) [ "$(cat "$FX/tag")" = 1 ] && { echo '{"name":"v1.2.0"}'; exit 0; }
    echo '{"message":"The target couldn'"'"'t be found."}'; echo 'curl: (22) The requested URL returned error: 404' >&2; exit 22 ;;
  *"actions/runs?workflow_id=ci.yml&status=success&ref=refs/heads/main"*) echo '{"workflow_runs":[{"title":"CI","commit_sha":"fff","status":"success"}]}' ;;
  *"actions/runs?workflow_id=cut.yml"*) cat "$FX/fjcutruns" 2>/dev/null || echo '{"workflow_runs":[]}' ;;
  */compare/fff...main) cat "$FX/fjcompare" ;;
  *"raw/config/ci/ci-budgets.json?ref=main") cat "$FX/budgets" ;;
  */actions/workflows/cut.yml/dispatches) echo "$d" >> "$FX/fjdispatched"; echo '{"id":5,"run_number":12}' ;;
  *) echo '{"message":"not found"}'; exit 22 ;;
esac
SH
  printf '#!/usr/bin/env bash\necho sekret\n' > "$SANDBOX/bin/rbw-fj"
  chmod +x "$SANDBOX/bin/curl-fj" "$SANDBOX/bin/rbw-fj"
  export SO_CURL=curl-fj SO_RBW=rbw-fj SO_FORGEJO_HOSTS=git.example.test
  board - g-1:done
  # A failed run is sent again at the same commit once main changes .forgejo/workflows/cut.yml.
  echo 1 > "$F/runend"
  run "$BIN"
  assert_failure
  echo '{"workflow_runs":[{"workflow_id":"other.yml","status":"running","index_in_repo":13},{"workflow_id":"cut.yml","status":"failure","commit_sha":"fff","index_in_repo":12}]}' > "$F/fjcutruns"
  # NEGATIVE CONTROL: the GitHub path of the same file is not what a Forgejo cut reads.
  echo '{"total_commits":1,"files":[{"filename":".github/workflows/cut.yml","status":"modified"}]}' > "$F/fjcompare"
  run "$BIN"
  assert_failure
  assert_output --partial 'FAILED game v1.2.0: the cut.yml run dispatched at fff ended failure with no tag'
  echo '{"total_commits":1,"files":[{"filename":".forgejo/workflows/cut.yml","status":"modified"}]}' > "$F/fjcompare"
  echo 0 > "$F/runend"
  run "$BIN"
  assert_success
  assert_output --partial 'main changed .forgejo/workflows/cut.yml since that run, so the cut is sent again at fff'
  assert_equal "$(sort -u "$F/fjdispatched")" '{"ref":"main","inputs":{"version":"1.2.0","sha":"fff"},"return_run_info":true}'
  assert_equal "$(wc -l < "$F/fjdispatched")" 2
  assert_equal "$(tail -n 1 "$F/waited")" 'git.example.test/o/game 12 cut.yml game v1.2.0'
  assert_output --partial 'the cut.yml run 12 for game v1.2.0 succeeded; the roll follows its tag'
  assert_output --partial 'game: Forgejo has no deployments API, so promote.deployment_suffix is skipped'
  grep -qx 'https://git.example.test/api/v1/repos/o/game/tags/v1.2.0' "$F/fj.urls"
  grep -qx 'https://git.example.test/api/v1/repos/o/game/actions/runs?workflow_id=ci.yml&status=success&ref=refs/heads/main&limit=50&page=1' "$F/fj.urls"
  grep -qx 'https://git.example.test/api/v1/repos/o/game/actions/runs?workflow_id=cut.yml&limit=20&page=1' "$F/fj.urls"
  [ ! -e "$F/dispatched" ]
  # A Forgejo project's tests must be head-tested: no tested-sha store is read there (negative control).
  rm -rf "$AGENTCTL_INBOX" "$F/fjdispatched" && echo 0 > "$F/tag"
  jq '.game.tests |= del(.tested)' "$F/conf.json" > "$F/c" && mv "$F/c" "$F/conf.json"
  run "$BIN"
  assert_failure
  assert_output --partial 'a Forgejo repo has no tested-sha store, so its tests need "tested": "head"'
  [ ! -e "$F/fjdispatched" ]
  # A checkout that commits the mirror marker lands on Forgejo; with its host not in SO_FORGEJO_HOSTS
  # it gets no token and no call.
  rm -rf "$AGENTCTL_INBOX" "$F/fj.urls"
  mkdir -p "$F/repo/.forgejo/workflows" && touch "$F/repo/.forgejo/workflows/mirror-to-github.yml"
  export SO_FORGEJO_HOSTS=other.test
  run "$BIN"
  assert_failure
  assert_output --partial 'its checkout lands on Forgejo, but no remote is on a host in SO_FORGEJO_HOSTS'
  [ ! -e "$F/fj.urls" ]
}
