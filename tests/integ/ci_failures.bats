#!/usr/bin/env bats
# ci-failures.py: the counting script behind the ci-cleanup skill (its Reds section). It lists runs from the run
# ledger (runs.jsonl and sync.json) and their jobs from the job archive (jobs.jsonl), both read by
# this tree's schedules-sync, and reads a cache of gh responses (ann-<job>.json, log-<job>.txt, and
# jobs-<run>-<attempt>.json for an attempt the archive lacks), so the fixture in
# tests/fixtures/ci-failures/ is a ledger, an archive and a cache and --offline runs it with no network.
# The fixture holds one case per bucket and flag; each test names the run it pins.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SCRIPT="$REPO_ROOT/.claude/skills/ops/ci-cleanup/ci-failures.py"
  CACHE="$SANDBOX/cache"
  cp -r "$REPO_ROOT/tests/fixtures/ci-failures" "$CACHE"
  export SCHEDULES_SYNC="$REPO_ROOT/.local/bin/schedules-sync" SCHEDULES_RUNS_LEDGER="$CACHE/runs.jsonl" SCHEDULES_JOBS_LEDGER="$CACHE/jobs.jsonl"
  export SCHEDULES_NOW=1793750700 # 2026-11-04T00:05Z, the fixture's sync.json synced_at
  # No junit unless a test gives one: an online run never reaches a real hub-cases.
  export HUB_CASES="$SANDBOX/hub-cases"
  printf '#!/bin/sh\necho "[]"\n' > "$HUB_CASES" && chmod +x "$HUB_CASES"
}

# junit_reply <json>: what the stub `hub-cases failed` prints for every attempt, with its argv logged
junit_reply() {
  printf '%s\n' "$1" > "$SANDBOX/junit.json"
  printf '#!/bin/sh\necho "$*" >> "%s/hub-cases.calls"\ncat "%s/junit.json"\n' "$SANDBOX" "$SANDBOX" > "$HUB_CASES"
}

# A junit report.xml failure of run 101's PlayMode tier, as hub_core::junit reads it (an NUnit case).
BROKEN_CASE='[{"tier":"playmode","suite":"Playground.PlayTests","name":"Broken","fullname":"Playground.PlayTests.Broken","message":"Expected 3 but was 4\n  at Playground.PlayTests.Broken () [0x00001] in Broken.cs:12"}]'

count() { python3 "$SCRIPT" --repo o/r --cache "$CACHE" --offline --until 2026-11-04T00:00:00Z --days 3 "$@"; }

# Print one field of the --json output, by a python expression over `d`.
field() { count --json | python3 -c "import json,sys; d=json.load(sys.stdin); print($1)"; }

# drop_run <id>: that run gone from the ledger
drop_run() { jq -c --argjson id "$1" 'select(.id != $id)' "$CACHE/runs.jsonl" > "$CACHE/l" && mv "$CACHE/l" "$CACHE/runs.jsonl"; }

sig() { field "[s for s in d['signatures'] if '$1' in s['signature']][0]['$2']"; }

@test "offline makes no gh call" {
  run count
  assert_success
  assert_not_called "gh "
}

@test "a cancelled run is not red, and a run before the window is not read (107, 108)" {
  assert_equal "$(field "d['runs'], d['red_runs'], d['cancelled']")" "8 5 1"
}

@test "each red run lands in one bucket; the gate job that failed after the suite is derived (101)" {
  assert_equal "$(field "sorted(d['buckets'].items())")" "[('check', 1), ('infra', 2), ('test', 2)]"
  assert_equal "$(field "d['derived_jobs']")" "1"
}

@test "the same test red on main and a branch is one signature, flagged main (101, 102)" {
  assert_equal "$(sig PlayTests.Broken runs)" "2"
  assert_equal "$(sig PlayTests.Broken bucket)" "test"
  assert_equal "$(sig PlayTests.Broken main)" "True"
}

@test "a run-name does not split a signature: main's \"Tests (all)\" red is the branch gate's \"Tests (affected)\" red (101, 102)" {
  jq -c 'if .id == 101 then .workflow = "Tests (all)" elif .id == 102 then .workflow = "Tests (affected)" else . end' "$CACHE/runs.jsonl" > "$CACHE/l" && mv "$CACHE/l" "$CACHE/runs.jsonl"
  assert_equal "$(sig PlayTests.Broken runs)" "2"
  assert_equal "$(sig PlayTests.Broken main)" "True"
  assert_equal "$(field "[s['signature'].split(' / ')[0] for s in d['signatures'] if 'PlayTests.Broken' in s['signature']]")" "['test.yml']"
}

@test "negative control: the same job and line in another workflow file is another signature, not main (101, 102)" {
  jq -c 'if .id == 101 then .path = ".github/workflows/nightly.yml" else . end' "$CACHE/runs.jsonl" > "$CACHE/l" && mv "$CACHE/l" "$CACHE/runs.jsonl"
  assert_equal "$(field "sorted(s['signature'].split(' / ')[0] for s in d['signatures'] if 'PlayTests.Broken' in s['signature'])")" "['nightly.yml', 'test.yml']"
  assert_equal "$(field "[s['main'] for s in d['signatures'] if s['signature'].startswith('test.yml / ') and 'PlayTests.Broken' in s['signature']]")" "[False]"
}

@test "a green sibling shard in the same run is not green@sha: shard names stay distinct (102)" {
  assert_equal "$(sig PlayTests.Broken green_sha)" "False"
}

@test "the signature is the output line, not the echoed script or post-job cleanup (101)" {
  run count
  refute_output --partial "source, not output"
  refute_output --partial "orphan processes"
}

@test "a job killed with exit 137 is infra (106)" {
  assert_equal "$(sig 'Unit tests' bucket)" "infra"
  assert_equal "$(sig 'Unit tests' why)" "killed (exit 137: OOM or runner)"
}

@test "a job canceled mid-run is infra, not a test red (103)" {
  assert_equal "$(sig 'operation was canceled' bucket)" "infra"
}

# kubelet_job <ann.json> [log.txt]: run 106's red job (1061) now says what that file says. Job 153041639363's
# annotations and its log (tests/fixtures/ci-failures-kubelet-exec/log.txt) are verbatim but for the node IP,
# redacted to 192.0.2.8 for the leak scan. The annotations are written inline so the case meets the base's
# code with its input in hand: fail-before reads a missing fixture file as structural, not the bug.
kubelet_job() {
  cp "$1" "$CACHE/ann-1061.json"
  [ -z "${2:-}" ] || cp "$2" "$CACHE/log-1061.txt"
}

@test "a job whose container hook exec to the kubelet failed is infra with its own reason: the annotations of dotfiles job 153041639363 (ar-10238)" {
  cat > "$SANDBOX/kubelet.json" <<'JSON'
[{"annotation_level":"failure","message":"Executing the custom container implementation failed. Please contact your self hosted runner administrator."},{"annotation_level":"failure","message":"Process completed with exit code 1."},{"annotation_level":"failure","message":"Error: failed to run script step: Internal error occurred: error sending request: Post \"https://192.0.2.8:10250/exec/arc-runners/arc-repo-dotfiles-pods-runner-86k5d-workflow/job?command=sh\u0026command=-e\u0026command=%2F__w%2F_temp%2F41b10f60-f8e8-11f1-a61e-b34e8555ba77.sh\u0026error=1\u0026output=1\": EOF"}]
JSON
  kubelet_job "$SANDBOX/kubelet.json"
  assert_equal "$(sig 'Unit tests' bucket)" "infra"
  assert_equal "$(sig 'Unit tests' why)" "kubelet exec failed (container hook)"
  # its signature is the kubelet line, not the hook line GitHub lists first, which every hook failure shares
  assert_equal "$(sig 'Unit tests' signature | grep -c 'error sending request')" "1"
}

@test "a job whose container left its pod is infra with its own reason: the annotations of dotfiles job 163750429854 (ar-12680)" {
  cat > "$SANDBOX/gone.json" <<'JSON'
[{"annotation_level":"failure","message":"Executing the custom container implementation failed. Please contact your self hosted runner administrator."},{"annotation_level":"failure","message":"Process completed with exit code 1."},{"annotation_level":"failure","message":"Error: failed to run script step: Internal error occurred: unable to upgrade connection: container not found (\"job\")"}]
JSON
  kubelet_job "$SANDBOX/gone.json"
  assert_equal "$(sig 'Unit tests' bucket)" "infra"
  assert_equal "$(sig 'Unit tests' why)" "job container gone from its pod (container hook)"
}

@test "a job whose container hook the kube API refused is infra with its own reason: the annotations of dotfiles job 141995487422 (ar-13017)" {
  cat > "$SANDBOX/refused.json" <<'JSON'
[{"annotation_level":"failure","message":"Executing the custom container implementation failed. Please contact your self hosted runner administrator."},{"annotation_level":"failure","message":"Process completed with exit code 1."},{"annotation_level":"failure","message":"Error: connect ECONNREFUSED 10.43.0.1:443"}]
JSON
  kubelet_job "$SANDBOX/refused.json"
  assert_equal "$(sig 'Unit tests' bucket)" "infra"
  assert_equal "$(sig 'Unit tests' why)" "kube API refused (container hook)"
  assert_equal "$(sig 'Unit tests' signature | grep -c 'connect ECONNREFUSED')" "1"
}

@test "negative control: a refused connection to another address is not the kube API's, so not infra (ar-13017)" {
  echo '[{"annotation_level": "failure", "message": "Error: connect ECONNREFUSED 127.0.0.1:443"}]' > "$SANDBOX/local.json"
  kubelet_job "$SANDBOX/local.json"
  refute [ "$(sig 'Unit tests' bucket)" = "infra" ]
  assert_equal "$(sig 'Unit tests' why)" ""
}

# editor_hang <innermost frames> [extra annotation message]: run 106's red job is a gate naming that startup hang.
editor_hang() {
  jq -n --arg m "FAIL EditMode  error: editor hung at startup (no log output for 180s) in: $1" --arg x "${2:-}" \
    '[{annotation_level:"failure",message:"Process completed with exit code 1."},{annotation_level:"failure",message:$m}]
     + (if $x == "" then [] else [{annotation_level:"failure",message:$x}] end)' > "$SANDBOX/hang.json"
  kubelet_job "$SANDBOX/hang.json"
}

@test "an editor hung at startup in a disk read is infra: the stacks of playground jobs 164275723778 and 164281997449 (ar-13215)" {
  editor_hang 'read <- LocalFileSystemPosix::Read <- LocalFileSystemPosix::Read <- ArtifactFileSystem::Read'
  assert_equal "$(sig 'editor hung' bucket)" "infra"
  assert_equal "$(sig 'editor hung' why)" "editor startup stalled in a disk read"
  editor_hang 'getdents64 <- readdir64 <- SystemNative_ReadDirR <- System.IO.Directory:GetFiles'
  assert_equal "$(sig 'editor hung' bucket)" "infra"
}

@test "negative control: an editor hung at startup outside a disk read is not infra, a branch's code can do it (ar-13215)" {
  editor_hang 'void <- ujob_execute_job <- LocalFileSystemPosix::Read'
  refute [ "$(sig 'editor hung' bucket)" = "infra" ]
  assert_equal "$(sig 'editor hung' why)" ""
}

@test "a test that failed beside a disk hang is the signature and not infra, as in playground job 164260049417 (ar-13215)" {
  editor_hang 'read <- LocalFileSystemPosix::Read' 'FAIL ShapeCityFloorsPlayTests  ==> 0/1 passed, 1 failed'
  refute [ "$(sig 'ShapeCityFloorsPlayTests' bucket)" = "infra" ]
  assert_equal "$(field "[s for s in d['signatures'] if 'editor hung' in s['signature']]")" "[]"
}

@test "with only the generic exit-code annotation, the same job's log buckets it infra with the kubelet reason (ar-10238)" {
  echo '[{"annotation_level": "failure", "message": "Process completed with exit code 1."}]' > "$SANDBOX/generic.json"
  kubelet_job "$SANDBOX/generic.json" "$REPO_ROOT/tests/fixtures/ci-failures-kubelet-exec/log.txt"
  assert_equal "$(sig 'Unit tests' bucket)" "infra"
  assert_equal "$(sig 'Unit tests' why)" "kubelet exec failed (container hook)"
}

@test "negative control: a job whose only line is a bare EOF is not infra (ar-10238)" {
  echo '[{"annotation_level": "failure", "message": "EOF"}]' > "$SANDBOX/eof.json"
  kubelet_job "$SANDBOX/eof.json"
  refute [ "$(sig 'Unit tests' bucket)" = "infra" ]
  assert_equal "$(sig 'Unit tests' why)" ""
}

@test "a docs check red then green on the same commit is flagged green@sha, with paths and numbers normalized (104, 105)" {
  assert_equal "$(sig 'words N > N' bucket)" "check"
  assert_equal "$(sig 'words N > N' green_sha)" "True"
  assert_equal "$(sig 'words N > N' signature)" "checks.yml / Checks / Docs within their budgets :: <path>: words N > N"
}

@test "negative control: without the main run, the shared test red is no longer flagged main" {
  drop_run 101
  assert_equal "$(sig PlayTests.Broken main)" "False"
}

@test "negative control: without the green run, the docs red is no longer green@sha" {
  drop_run 105
  assert_equal "$(sig 'words N > N' green_sha)" "False"
}

@test "a run red only on the gate line is pending, listed but not red (109)" {
  assert_equal "$(field "d['red_runs'], d['pending_runs']")" "5 1"
  assert_equal "$(sig 'Merge gate line' bucket)" "pending"
  run count
  assert_output --partial "1 pending"
}

@test "negative control: the same red on any other step is a check red (109)" {
  sed -i 's/Merge gate line/Docs gate line/' "$CACHE/jobs.jsonl"
  assert_equal "$(field "d['red_runs'], d['pending_runs']")" "6 0"
  assert_equal "$(sig 'Docs gate line' bucket)" "check"
}

@test "the pending steps are run-classes.toml's [pending] steps, the list the pr-ci rows read: naming the other step there makes it pending (109, ar-8879)" {
  sed -i 's/Merge gate line/Docs gate line/' "$CACHE/jobs.jsonl"
  sed 's/^steps = \["merge gate line"\]$/steps = ["docs gate line"]/' "$REPO_ROOT/.config/ci/run-classes.toml" > "$BATS_TEST_TMPDIR/run-classes.toml"
  run grep -c '^steps = \["docs gate line"\]$' "$BATS_TEST_TMPDIR/run-classes.toml"
  assert_output 1
  export SCHEDULES_RUN_CLASSES="$BATS_TEST_TMPDIR/run-classes.toml"
  assert_equal "$(field "d['red_runs'], d['pending_runs']")" "5 1"
  assert_equal "$(sig 'Docs gate line' bucket)" "pending"
}

@test "negative control: a ledger last synced before the window ends is PARTIAL, exit 3, never a quiet low count" {
  sed -i 's/2026-11-04T00:05:00Z/2026-11-03T23:59:00Z/' "$CACHE/sync.json"
  run count
  assert_failure 3
  assert_output --partial 'not yet past 2026-11-04T00:00:00Z'
  assert_output --partial 'PARTIAL'
  run --separate-stderr field "d['partial_why']"
  assert_output 'run ledger: o/r last synced 2026-11-03T23:59:00Z, not yet past 2026-11-04T00:00:00Z'
}

@test "a run ledger down for every repo (schedules-sync exit 5) prints unreadable: on stderr, so a watch reads no reading, never a trip (ar-9126)" {
  printf '#!/bin/sh\necho "ledger down: GitHub REST budget under the reserve: waits for the reset, resets 2026-12-11T18:48:14Z" >&2\nexit 5\n' > "$SANDBOX/sync-down"
  chmod +x "$SANDBOX/sync-down"
  SCHEDULES_SYNC="$SANDBOX/sync-down" run --separate-stderr count --json
  assert_failure 3
  assert_equal "$stderr" 'unreadable: run ledger: ledger down: GitHub REST budget under the reserve: waits for the reset, resets 2026-12-11T18:48:14Z'
  assert_equal "$(python3 -c "import json,sys; print(json.loads(sys.argv[1])['partial_why'])" "$output")" 'run ledger: ledger down: GitHub REST budget under the reserve: waits for the reset, resets 2026-12-11T18:48:14Z'
}

@test "a ledger down that says nothing (exit 5, no output) is still unreadable, PARTIAL exit 3, never a parse traceback" {
  printf '#!/bin/sh\nexit 5\n' > "$SANDBOX/sync-mute"
  chmod +x "$SANDBOX/sync-mute"
  SCHEDULES_SYNC="$SANDBOX/sync-mute" run --separate-stderr count --json
  assert_failure 3
  assert_equal "$stderr" 'unreadable: run ledger: exit 5'
}

@test "negative control: a repo's own ledger failure (exit 1) prints no unreadable: line, it stays PARTIAL" {
  printf '#!/bin/sh\necho "o/r last synced 2026-11-03T20:00:00Z, older than 30m" >&2\nexit 1\n' > "$SANDBOX/sync-own"
  chmod +x "$SANDBOX/sync-own"
  SCHEDULES_SYNC="$SANDBOX/sync-own" run --separate-stderr count --json
  assert_failure 3
  assert_equal "$stderr" 'run ledger: o/r last synced 2026-11-03T20:00:00Z, older than 30m'
}

@test "SENTINEL_SINCE starts the window at a watch's fix: the runs before it are not read; one before the window changes nothing (negative control)" {
  SENTINEL_SINCE=$(date -d 2026-11-03T13:15:00Z +%s) run field "d['since'], d['runs'], d['red_runs']"
  assert_success
  assert_output "2026-11-03T13:15:00Z 4 1"
  SENTINEL_SINCE=$(date -d 2026-10-01T00:00:00Z +%s) run field "d['since'], d['runs'], d['red_runs']"
  assert_output "2026-11-01T00:00:00Z 8 5"
  # a fix after the window's end leaves an empty window ending there, never one that ends before it starts
  SENTINEL_SINCE=$(date -d 2026-11-05T00:00:00Z +%s) run field "d['since'], d['until'], d['runs']"
  assert_output "2026-11-04T00:00:00Z 2026-11-04T00:00:00Z 0"
}

@test "jobs come from the job archive; an attempt it lacks is read from gh's cache and counted in jobs_from_gh (104)" {
  assert_equal "$(field "d['jobs_from_gh'], d['partial']")" "0 False"
  jq -c 'select(.run_id == 104) | {jobs: [.jobs[] | .html_url = .url | del(.url)]}' "$CACHE/jobs.jsonl" > "$CACHE/jobs-104-1.json"
  jq -c 'select(.run_id != 104)' "$CACHE/jobs.jsonl" > "$CACHE/j" && mv "$CACHE/j" "$CACHE/jobs.jsonl"
  assert_equal "$(field "d['jobs_from_gh'], d['red_runs']")" "1 5"
  assert_equal "$(sig 'words N > N' bucket)" "check"
}

@test "an attempt the archive lacks is read from gh in pages of 30, every page: its red job on page 2 counts and the cache keeps both pages (104, ar-2940)" {
  jq -c 'select(.run_id == 104) | [.jobs[] | .html_url = .url | del(.url)] | [{total_count: 2, jobs: [.[0] | .id = 1049 | .name = "Lint" | .conclusion = "success"]}, {total_count: 2, jobs: .}]' "$CACHE/jobs.jsonl" > "$GH_FIXTURE/pages"
  jq -c 'select(.run_id != 104)' "$CACHE/jobs.jsonl" > "$CACHE/j" && mv "$CACHE/j" "$CACHE/jobs.jsonl"
  gh_script '[ "$*" = "api repos/o/r/actions/runs/104/attempts/1/jobs?per_page=30 --paginate --slurp" ] && { cat "$GH_FIXTURE/pages"; exit 0; }; echo "[]"'
  run --separate-stderr python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
  assert_success
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['jobs_from_gh'], d['red_runs'], sorted(d['buckets'].items()))" "$output")" "False 1 5 [('check', 1), ('infra', 2), ('test', 2)]"
  assert_equal "$(jq -c '[.jobs[].id]' "$CACHE/jobs-104-1.json")" "[1049,1041]"
}

@test "every reader of an attempt's jobs list pages at schedules-sync's JOBS_PAGE: ci-failures and the hub run page too (ar-2940)" {
  page=$(sed -n 's/^JOBS_PAGE = \([0-9]*\)$/\1/p' "$REPO_ROOT/.local/src/schedules-sync/schedules_sync/config.py")
  [ -n "$page" ]
  assert_equal "$(sed -n 's/^JOBS_PAGE = \([0-9]*\)$/\1/p' "$SCRIPT")" "$page"
  assert_equal "$(grep -o 'attempts/{}/jobs?per_page=[0-9]*' "$REPO_ROOT/.local/src/hub-core/src/run_page.rs" | cut -d= -f2)" "$page"
}

@test "negative control: an attempt in neither the archive nor the cache has no jobs, so its red is not read (104)" {
  jq -c 'select(.run_id != 104)' "$CACHE/jobs.jsonl" > "$CACHE/j" && mv "$CACHE/j" "$CACHE/jobs.jsonl"
  assert_equal "$(field "d['red_runs']")" "4"
}

@test "negative control: a job archive that cannot be read is PARTIAL, exit 3" {
  rm "$CACHE/jobs.jsonl"
  run count
  assert_failure 3
  assert_output --partial PARTIAL
}

# unserved_105 <attempt conclusion or "down">: green run 105 leaves the archive and its jobs list answers 502;
# GitHub answers its attempt read with that conclusion, or a 502 too when "down"
unserved_105() {
  jq -c 'select(.run_id != 105)' "$CACHE/jobs.jsonl" > "$CACHE/j" && mv "$CACHE/j" "$CACHE/jobs.jsonl"
  printf '%s\n' "$1" > "$GH_FIXTURE/attempt"
  gh_script <<'SH'
case "$1 $2" in
  "api repos/o/r/actions/runs/105/attempts/1/jobs"*) echo "gh: Server Error (HTTP 502)" >&2; exit 1 ;;
  "api repos/o/r/actions/runs/105/attempts/1") grep -qx down "$GH_FIXTURE/attempt" && { echo "gh: Server Error (HTTP 502)" >&2; exit 1; }; cat "$GH_FIXTURE/attempt"; exit 0 ;;
esac
echo "[]"
SH
  python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
}

@test "a green attempt's jobs list GitHub will not serve is unserved, not PARTIAL: red counts exact, its green@sha lead missing, not cached (104, 105, ar-4272)" {
  run --separate-stderr unserved_105 success
  assert_success
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['red_runs'], sorted(d['buckets'].items()), d['unserved'])" "$output")" "False 5 [('check', 1), ('infra', 2), ('test', 2)] ['gh api repos/o/r/actions/runs/105/attempts/1/jobs?per_page=30 --paginate --slurp: gh: Server Error (HTTP 502)']"
  assert_equal "$(python3 -c "import json,sys; print([s['green_sha'] for s in json.loads(sys.argv[1])['signatures'] if 'words N > N' in s['signature']])" "$output")" "[False]"
  [ ! -e "$CACHE/jobs-105-1.json" ]
}

@test "negative control: a 5xx on the jobs list of an attempt GitHub says failed is PARTIAL, exit 3 (105)" {
  run --separate-stderr unserved_105 failure
  assert_failure 3
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['unserved'])" "$output")" "True []"
}

@test "negative control: a 5xx on a jobs list with the attempt read failing too (Actions down) is PARTIAL, exit 3 (105)" {
  run --separate-stderr unserved_105 down
  assert_failure 3
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['partial_why'])" "$output")" "True gh api repos/o/r/actions/runs/105/attempts/1/jobs?per_page=30 --paginate --slurp: gh: Server Error (HTTP 502)"
}

# online <gh stderr>: a run that reaches gh, whose `run view` (a job's log) fails with that message
online() {
  printf '%s\n' "$1" > "$GH_FIXTURE/err"
  gh_script '[ "$1 $2" = "run view" ] && { cat "$GH_FIXTURE/err" >&2; exit 1; }; echo "[]"'
  rm -f "$CACHE/log-1061.txt"
  python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
}

@test "a job GitHub stored no log for is read from its annotations and listed, not PARTIAL (106)" {
  run --separate-stderr online "log not found: 1061"
  assert_success
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['logs_missing'], d['red_runs'], d['buckets']['infra'])" "$output")" "False [1061] 5 2"
  assert_equal "$(python3 -c "import json,sys; print([r['line'] for r in json.loads(sys.argv[1])['records'] if r['run'] == 106][0])" "$output")" "(no log on GitHub)"
}

# ar-13405: a re-run was going when the nightly read the failed attempt's log, and the whole repo's CI came out partial
@test "a failed job whose run is going again has no log yet: listed, not PARTIAL, and read again by the next pass (106)" {
  run --separate-stderr online "run 106 is still in progress; logs will be available when it is complete"
  assert_success
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['logs_missing'], d['red_runs'])" "$output")" "False [1061] 5"
  [ ! -e "$CACHE/log-1061.txt" ]
}

@test "negative control: any other gh error on a log is PARTIAL, exit 3, and partial_why names the call" {
  run --separate-stderr online "HTTP 502: Bad Gateway"
  assert_failure 3
  assert_equal "$(python3 -c "import json,sys; d=json.loads(sys.argv[1]); print(d['partial'], d['partial_why'])" "$output")" "True gh run view -R o/r --job 1061 --log-failed: HTTP 502: Bad Gateway"
}

# gh's own run-log cache is kept private by the wrapper (gh_wrapper.bats, ar-3387); this cache is the script's.
@test "a job log read is cached whole, and no temp entry is left" {
  gh_script <<'SH'
if [ "$1 $2" = "run view" ]; then
  printf 'Unit tests\tRun\t2026-11-03T10:00:00.0000000Z killed by the stub\n'
  exit 0
fi
echo "[]"
SH
  rm -f "$CACHE/log-1061.txt"
  run --separate-stderr python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
  assert_success
  assert_equal "$(python3 -c "import json,sys; print(json.loads(sys.argv[1])['partial'])" "$output")" "False"
  grep -q 'killed by the stub' "$CACHE/log-1061.txt"
  assert_equal "$(find "$CACHE" -maxdepth 1 -name '*.tmp' | wc -l)" "0"
}

@test "a full read has no partial_why" {
  run --separate-stderr online "log not found: 1061"
  assert_success
  assert_equal "$(python3 -c "import json,sys; print(json.loads(sys.argv[1])['partial_why'])" "$output")" "None"
}

@test "a failed job whose attempt's junit holds a failure of its tier is named by that case: name and message are its line and signature, the stack its errors (ar-13014)" {
  printf '%s\n' "$BROKEN_CASE" > "$CACHE/junit-101-1.json"
  rec="[r for r in d['records'] if r['run'] == 101 and r['job'] == 'PlayMode 1'][0]"
  assert_equal "$(field "$rec['line']")" "Playground.PlayTests.Broken: Expected 3 but was 4"
  assert_equal "$(field "$rec['case']")" "Playground.PlayTests.Broken"
  assert_equal "$(field "$rec['signature']")" "test.yml / PlayMode N / Run suite :: Playground.PlayTests.Broken: Expected N but was N"
  assert_equal "$(field "$rec['errors'][1]")" "at Playground.PlayTests.Broken () [0x00001] in Broken.cs:12"
  assert_equal "$(field "$rec['bucket']")" "test"
  # the bucket counts are the same as with no junit
  assert_equal "$(field "sorted(d['buckets'].items())")" "[('check', 1), ('infra', 2), ('test', 2)]"
}

@test "negative control: with no junit for the attempt the line is the log's, and a case of another tier is not lent to the job (ar-13014)" {
  rec="[r for r in d['records'] if r['run'] == 101 and r['job'] == 'PlayMode 1'][0]"
  assert_equal "$(field "$rec['case']")" "None"
  assert_equal "$(field "'Broken' in $rec['line'] and 'Expected' not in $rec['line']")" "True"
  printf '%s\n' "${BROKEN_CASE//playmode/editmode}" > "$CACHE/junit-101-1.json"
  assert_equal "$(field "$rec['case']")" "None"
}

@test "online, the junit comes from hub-cases failed for the repo, run and attempt, is cached, and leaves an infra job's line alone (ar-13014)" {
  junit_reply "${BROKEN_CASE//playmode/checks}"
  gh_script 'echo "[]"'
  run --separate-stderr python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
  assert_success
  grep -qx 'failed --repo o/r --run 101 --attempt 1' "$SANDBOX/hub-cases.calls"
  [ -f "$CACHE/junit-101-1.json" ]
  # job 1061 "Checks" is infra (exit 137): the checks-tier case does not replace its line
  assert_equal "$(python3 -c "import json,sys; print([r['case'] for r in json.loads(sys.argv[1])['records'] if r['run'] == 106][0])" "$output")" "None"
  # job 1041 "Checks" is a docs check red: it takes the case
  assert_equal "$(python3 -c "import json,sys; print([r['case'] for r in json.loads(sys.argv[1])['records'] if r['run'] == 104][0])" "$output")" "Playground.PlayTests.Broken"
}

@test "negative control: a hub-cases failed that exits non-zero is not cached and not PARTIAL; the line is the log's (ar-13014)" {
  printf '#!/bin/sh\necho "gh: no such run" >&2\nexit 1\n' > "$HUB_CASES"
  gh_script 'echo "[]"'
  run --separate-stderr python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
  assert_success
  assert_equal "$(python3 -c "import json,sys; print(json.loads(sys.argv[1])['partial'])" "$output")" "False"
  [ ! -f "$CACHE/junit-101-1.json" ]
}

@test "negative control: two red shards of the tier in one attempt cannot say whose failure it is, so neither takes the case; the derived gate never does (ar-13014)" {
  printf '%s\n' "$BROKEN_CASE" > "$CACHE/junit-101-1.json"
  jq -c 'if .run_id == 101 then .jobs += [(.jobs[0] | .id = 1013 | .name = "PlayMode 2")] else . end' "$CACHE/jobs.jsonl" > "$CACHE/j" && mv "$CACHE/j" "$CACHE/jobs.jsonl"
  assert_equal "$(field "[r['case'] for r in d['records'] if r['run'] == 101]")" "[None, None, None]"
}

@test "negative control: a hub-cases failed reply that is not JSON is a failed read, not a traceback (ar-13014)" {
  printf '#!/bin/sh\necho "warning: old build"\n' > "$HUB_CASES"
  gh_script 'echo "[]"'
  run --separate-stderr python3 "$SCRIPT" --repo o/r --cache "$CACHE" --until 2026-11-04T00:00:00Z --days 3 --json
  assert_success
  [ ! -f "$CACHE/junit-101-1.json" ]
  [[ "$stderr" == *"not JSON: warning: old build"* ]]
}
