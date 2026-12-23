#!/usr/bin/env bats
# quarantine gate (ar-8975): ucp-4132 closed done on #3782 while config/ci/quarantine.txt still named it as
# owner of 7 entries, and quarantine-expiry tripped on the closed owner, the fifth time for that family.
# A full landing whose head still names a row it closes is stopped; re-pointed or lifted entries pass.

load common

# real_git: the sandbox's bin stubs git; these cases need the real one (sub_fixture does the same). The sandbox's
# agent-queue stays on PATH, so the gate's row_worker reads the sandbox store, never the PATH one (ar-10893).
real_git() {
  mkdir -p "$SANDBOX/queue-bin" && ln -sf "$SANDBOX/bin/agent-queue" "$SANDBOX/queue-bin/agent-queue"
  export PATH="$SANDBOX/queue-bin:${PATH#"$SANDBOX/bin:"}"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
}

# play_repo: a checkout shaped like unity-core-playground's, its reader a stand-in for
# scripts/test/quarantine.py that prints `report --json` from --file with the same row regex.
play_repo() {
  real_git
  git init -q "$SANDBOX/play" && cd "$SANDBOX/play"
  mkdir -p scripts/test config/ci
  cat >scripts/test/quarantine.py <<'EOF'
import json, re, sys
if sys.argv[1:3] != ["report", "--json"] or sys.argv[3] != "--file":
    sys.exit(64)
ROW = re.compile(r'^"?([a-z][a-z0-9]*-\d+)\b')
tests = []
for line in open(sys.argv[4]):
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    if line == "BROKEN":
        sys.exit("quarantine.txt: line 1 is not <test> <date> <cause> <owner>")
    test, owner = line.split()[0], line.split("  ")[-1]
    m = ROW.match(owner)
    tests.append({"test": test, "row": m.group(1) if m else owner, "owner": owner})
print(json.dumps({"tests": tests}))
EOF
  printf '%s\n' "$@" >config/ci/quarantine.txt
  git add -A && git commit -q -m fixture
}

# land_gate <item json> [partial] [done_as]: the shipped gate against HEAD of the current checkout, the open
# queue the sandbox store (common's `item`; none by default).
land_gate() {
  . "$REPO_ROOT/.local/lib/scratch.sh"   # scratch_mktemp, which the entry sources; no SCRATCH, so the system temp dir
  source_untraced "$REPO_ROOT/.local/src/agent-land/agent-land"
  it=$1 partial=${2:-0} done_as=${3:-} item=ar-x dry=1   # dry: a refusal here writes no land-failed event
  gate_op quarantine
}

OWNED=(
  'Play.A.One  2026-12-20  cause=flaky run=1  "ucp-4132 P1 owner"'
  'Play.A.Two  2026-12-20  cause=flaky run=1  "ucp-4132"'
  'Play.B.One  2026-12-21  cause=flaky run=2  "ucp-4542 P2 owner"'
)

@test "quarantine: a landing that closes its row while the list still names it is refused, naming the row and its tests (ar-8975)" {
  play_repo "${OWNED[@]}"
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_failure 1
  assert_output --partial 'quarantine failed: config/ci/quarantine.txt still names row(s) this landing closes: ucp-4132 owns 2 (Play.A.One, Play.A.Two)'
  assert_output --partial 're-point each line'
  refute_output --partial 'ucp-4542 owns'
}

@test "quarantine: a row the landing takes is checked as its own row is" {
  play_repo "${OWNED[@]}"
  run land_gate '{"row":"agent-runtime:ar-1","takes":"unity:ucp-4542"}'
  assert_failure 1
  assert_output --partial 'ucp-4542 owns 1 (Play.B.One)'
}

@test "quarantine: entries re-pointed to the open row pass, and no line names the closed row" {
  play_repo "${OWNED[@]}"
  sed -i 's/"ucp-4132[^"]*"/"ucp-4542 P2 owner"/' config/ci/quarantine.txt
  git commit -qam repoint
  run grep -c 'ucp-4132' config/ci/quarantine.txt
  assert_output 0
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_success
}

@test "quarantine: entries lifted (deleted) pass" {
  play_repo "${OWNED[@]}"
  sed -i '/ucp-4132/d' config/ci/quarantine.txt
  git commit -qam lift
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_success
}

@test "quarantine: only HEAD counts, so an uncommitted re-point is still refused" {
  play_repo "${OWNED[@]}"
  sed -i '/ucp-4132/d' config/ci/quarantine.txt
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_failure 1
  assert_output --partial 'ucp-4132 owns 2'
}

@test "quarantine: a --partial landing closes no row and is not checked" {
  play_repo "${OWNED[@]}"
  run land_gate '{"row":"agent-runtime:ucp-4132"}' 1
  assert_success
}

@test "quarantine: a repo without the reader and the list is not checked" {
  real_git
  git init -q "$SANDBOX/plain" && cd "$SANDBOX/plain"
  git commit -q --allow-empty -m empty
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_success
}

@test "quarantine: a list the reader cannot parse stops the landing, never passes it" {
  play_repo BROKEN
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_failure 1
  assert_output --partial 'quarantine failed: could not read config/ci/quarantine.txt at HEAD (quarantine.txt: line 1 is not'
}

@test "quarantine: a row another open item still works stays open, so its entries do not stop this landing" {
  play_repo "${OWNED[@]}"
  item ar-y board:agent-runtime:ar-2 '' '' unity:UCP-4542
  run agent-queue owner-check --self ar-x --row unity:ucp-4542
  assert_failure 3
  assert_output --regexp $'^unity:ucp-4542\tar-y\trunning\t'
  run land_gate '{"row":"agent-runtime:ar-1","takes":"unity:ucp-4542"}'
  assert_success
}

@test "quarantine: a row named in upper case is matched as the list's lower-case id" {
  play_repo "${OWNED[@]}"
  run land_gate '{"row":"agent-runtime:ar-1","takes":"unity:UCP-4542"}'
  assert_failure 1
  assert_output --partial 'ucp-4542 owns 1 (Play.B.One)'
}

@test "quarantine: run from a subdirectory, the gate still reads the list at the repo root" {
  play_repo "${OWNED[@]}"
  cd scripts
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_failure 1
  assert_output --partial 'ucp-4132 owns 2'
}

@test "quarantine: the reader runs from HEAD, so an uncommitted edit to it changes nothing" {
  play_repo "${OWNED[@]}"
  echo 'print("{}")' >scripts/test/quarantine.py
  run land_gate '{"row":"agent-runtime:ucp-4132"}'
  assert_failure 1
  assert_output --partial 'ucp-4132 owns 2'
}

@test "quarantine: another PR of a done item (more, again) closes no row and is not checked" {
  play_repo "${OWNED[@]}"
  run land_gate '{"row":"agent-runtime:ucp-4132"}' 0 more
  assert_success
  run land_gate '{"row":"agent-runtime:ucp-4132"}' 0 again
  assert_success
}

@test "quarantine: the reader and list paths are the ones schedules-sync reads (QUARANTINE_FILES)" {
  # The gate's READER and LIST, each a [dir, file] pair.
  run sed -n 's/^const \(READER\|LIST\): \[&str; 2\] = \["\(.*\)", "\(.*\)"\];$/"\2\/\3"/p' "$REPO_ROOT/.local/src/fleet/src/land/gate/quarantine.rs"
  assert_equal "${#lines[@]}" 2
  run grep -Fx "QUARANTINE_FILES = (${lines[0]}, ${lines[1]})" "$REPO_ROOT/.local/src/schedules-sync/schedules_sync/config.py"
  assert_success
}
