#!/usr/bin/env bats
# pool-test-failures: the runner pool's failing-test ledger, read from red Tests runs' summary
# artifacts (ar-171, ucp-2536, ar-5734). gh is a stub on PATH that serves a canned run list; the
# summaries come from a stub of the playground's artifactStore lister (the home store), and a project
# with no artifactStore is refused. Each call is logged, so a run is never read twice.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/pool-test-failures"
  LEDGER="$XDG_STATE_HOME/unity-test-runs/pool-failures.tsv"
  GHD="$SANDBOX/gh"
  mkdir -p "$GHD"
  export GHD
  # The playground checkout, with feat/x checked out in a worktree.
  git init -q -b main "$SANDBOX/pg"
  git -C "$SANDBOX/pg" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/pg" worktree add -q -b feat/x "$SANDBOX/pg-agent-1" 2>/dev/null
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  # unity-core-playground declares its artifactStore, so its summaries are read from the home store;
  # "other" has none, so it is refused.
  printf '{"paths":{"%s":"unity-core-playground"},"trackers":{"unity-core-playground":{"github":"Org/pg","artifactStore":".github/actions/artifact/artifact.py"},"other":{"github":"Org/other"}}}\n' "$SANDBOX/pg" > "$PROJECT_MAP_FILE"
  mkdir -p "$SANDBOX/pg/.github/actions/artifact"
  cat > "$SANDBOX/pg/.github/actions/artifact/artifact.py" <<'PY'
import os, shutil, sys
ghd, a = os.environ["GHD"], sys.argv[1:]
open(ghd + "/calls.log", "a").write("store " + " ".join(a) + "\n")
if os.environ.get("GITHUB_REPOSITORY") != "Org/pg":
    sys.exit("wrong repo")
run = a[a.index("--run") + 1]
if a[0] == "ls":
    if os.path.exists(ghd + "/ls.fail"):
        sys.exit(1)
    for n in [n for n in open(ghd + "/store." + run).read().split() if n.startswith(a[1])]:
        print(n, run, "2026-11-28T00:00:00Z", 100)
elif a[0] == "get":
    if os.path.exists(ghd + "/download." + run + ".fail"):
        sys.exit(1)
    shutil.copy(ghd + "/" + run + "." + a[1] + ".txt", a[a.index("--dir") + 1] + "/summary.txt")
PY
  gh_script <<'SH'
echo "$*" >> "$GHD/calls.log"
case "$1 $2" in
  "run list") [ -f "$GHD/list.fail" ] && exit 1
    while [ $# -gt 0 ] && [ "$1" != --jq ]; do shift; done
    jq -r "$2" "$GHD/runs.json" ;;
esac
SH
}

# artifacts <run id> <name>...: the run's artifacts in the store.
artifacts() {
  local id="$1"; shift
  printf '%s\n' "$@" > "$GHD/store.$id"
}

@test "cases: each failed case once, from FAIL lines only, across a full run's summary and its shards" {
  mkdir -p "$SANDBOX/a/playmode-summary" "$SANDBOX/a/playmode-shard-1"
  printf 'ok    APlayTests  ==> 3/3 passed\nFAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One\tP.B.Two\nFAIL  CPlayTests  crashed\nUNCONFIRMED DPlayTests  did not pass in its batch\nNOT RUN EPlayTests  after the first FAIL\n' > "$SANDBOX/a/playmode-summary/summary.txt"
  # no final newline: the next file's first line must not run into it
  printf 'FAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One' > "$SANDBOX/a/playmode-shard-1/summary.txt"
  mkdir -p "$SANDBOX/a/playmode-shard-2"
  printf 'FAIL  FPlayTests  ==> 0/1 passed\tcases:\tP.F.One\n' > "$SANDBOX/a/playmode-shard-2/summary.txt"
  run "$SUBJECT" cases "$SANDBOX/a"
  assert_success
  assert_output $'P.B.One\nP.B.Two\nP.F.One'
}

@test "cases: a class run alone stops at batch:, so neither the marker nor its batch-only cases are read" {
  mkdir -p "$SANDBOX/a/playmode-shard-1"
  printf 'FAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One\tbatch:\tP.B.Two\tP.B.Three\n' > "$SANDBOX/a/playmode-shard-1/summary.txt"
  run "$SUBJECT" cases "$SANDBOX/a"
  assert_success
  assert_output 'P.B.One'
}

@test "cases: an empty cases: field right before batch: reads nothing" {
  mkdir -p "$SANDBOX/a/playmode-shard-1"
  printf 'FAIL  BPlayTests  ==> 0/3 passed\tcases:\t\tbatch:\tP.B.Two\n' > "$SANDBOX/a/playmode-shard-1/summary.txt"
  run "$SUBJECT" cases "$SANDBOX/a"
  assert_success
  assert_output ''
}

@test "sync: each red run's failed cases land once, keyed by branch and its worktree here" {
  local now t1 t2
  now="$(date +%s)" t1=$((now - 1200)) t2=$((now - 600))
  # a nightly (schedule) is NIGHTLY's, and a run past MAX_AGE_H is not read: neither is asked about
  jq -n --arg a "$(date -u -d "@$t1" +%FT%TZ)" --arg b "$(date -u -d "@$t2" +%FT%TZ)" --arg old "$(date -u -d "@$((now - 90000))" +%FT%TZ)" \
    '[{databaseId: 202, attempt: 1, event: "workflow_dispatch", headBranch: "feat/y", updatedAt: $b},
      {databaseId: 101, attempt: 1, event: "workflow_dispatch", headBranch: "feat/x", updatedAt: $a},
      {databaseId: 505, attempt: 1, event: "schedule", headBranch: "main", updatedAt: $b},
      {databaseId: 606, attempt: 1, event: "workflow_dispatch", headBranch: "feat/w", updatedAt: $old}]' > "$GHD/runs.json"
  artifacts 101 playmode-shard-1 playmode-shard-2 test-runs-playmode-1 playmode-plan
  artifacts 202 editmode-summary
  printf 'FAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One\n' > "$GHD/101.playmode-shard-1.txt"
  printf 'ok    CPlayTests  ==> 2/2 passed\n' > "$GHD/101.playmode-shard-2.txt"
  printf 'FAIL  EditMode  ==> 9/10 passed\tcases:\tP.E.One\n' > "$GHD/202.editmode-summary.txt"

  run "$SUBJECT" sync
  assert_success
  # oldest first; a branch with no worktree here is -
  [ "$(cat "$LEDGER")" = "$(printf '%s\tpg-agent-1\tfeat/x\tP.B.One\n%s\t-\tfeat/y\tP.E.One' "$t1" "$t2")" ]
  # only the summary artifacts are read, never the logs or the plan; one get each, and GitHub is never asked for one
  run grep 'store get' "$GHD/calls.log"
  assert_output --partial 'get playmode-shard-1 --run 101'
  assert_output --partial 'get playmode-shard-2 --run 101'
  refute_output --partial 'test-runs'
  refute_output --partial 'playmode-plan'
  run grep -E 'runs/|run download' "$GHD/calls.log"
  assert_failure
  run grep -E 'runs/(505|606)|run (505|606)' "$GHD/calls.log"
  assert_failure

  # a second sync reads no run again
  : > "$GHD/calls.log"
  run "$SUBJECT" sync
  assert_success
  [ "$(wc -l < "$LEDGER")" = 2 ]
  run grep -c 'store \(ls\|get\)' "$GHD/calls.log"
  assert_output 0
}

@test "sync: a run whose artifacts could not be read is tried again, up to TRIES; a red with no summary is read as none" {
  local at; at="$(date -u -d '-10 min' +%FT%TZ)"
  jq -n --arg at "$at" '[{databaseId: 303, attempt: 1, event: "workflow_dispatch", headBranch: "feat/z", updatedAt: $at},
          {databaseId: 404, attempt: 1, event: "workflow_dispatch", headBranch: "feat/z", updatedAt: $at},
          {databaseId: 707, attempt: 1, event: "workflow_dispatch", headBranch: "feat/v", updatedAt: $at}]' > "$GHD/runs.json"
  artifacts 707 playmode-shard-1
  touch "$GHD/download.707.fail"
  artifacts 303 playmode-shard-1
  artifacts 404 playmode-plan
  printf 'FAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One\n' > "$GHD/303.playmode-shard-1.txt"
  touch "$GHD/download.303.fail"
  run "$SUBJECT" sync
  assert_success
  [ ! -s "$LEDGER" ]
  rm "$GHD/download.303.fail"; : > "$GHD/calls.log"
  run "$SUBJECT" sync
  assert_success
  [ "$(cut -f3,4 "$LEDGER")" = "$(printf 'feat/z\tP.B.One')" ]
  # 404 left no summary, so it was marked read and is not asked about again
  run grep -c 'store ls .* 404' "$GHD/calls.log"
  assert_output 0
  # 707 never downloads: its third failed read gives it up, and a fourth sync does not ask
  run "$SUBJECT" sync
  assert_output --partial 'run 707 unreadable 3 times, given up'
  : > "$GHD/calls.log"
  run "$SUBJECT" sync
  run grep -c 'run 707' "$GHD/calls.log"
  assert_output 0
}

@test "sync: a failed run list exits 1 and writes nothing; no checkout exits 2" {
  echo '[]' > "$GHD/runs.json"
  touch "$GHD/list.fail"
  run "$SUBJECT" sync
  assert_failure 1
  [ ! -s "$LEDGER" ]
  POOL_FAILURES_PROJECT=nope run "$SUBJECT" sync
  assert_failure 2
  assert_output --partial 'no checkout of nope'
}

@test "sync: a project with no artifactStore exits 2 before any run is listed: GitHub holds no summaries" {
  git init -q -b main "$SANDBOX/ot"
  jq --arg p "$SANDBOX/ot" '.paths[$p] = "other"' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.tmp" && mv "$PROJECT_MAP_FILE.tmp" "$PROJECT_MAP_FILE"
  echo '[]' > "$GHD/runs.json"
  POOL_FAILURES_PROJECT=other run "$SUBJECT" sync
  assert_failure 2
  assert_output --partial 'other declares no artifactStore'
  [ ! -e "$GHD/calls.log" ]
}

@test "sync: a failed store listing is an unreadable run, tried again; a missing lister or slug exits 2" {
  local at; at="$(date -u -d '-10 min' +%FT%TZ)"
  jq -n --arg at "$at" '[{databaseId: 909, attempt: 1, event: "workflow_dispatch", headBranch: "feat/s", updatedAt: $at}]' > "$GHD/runs.json"
  artifacts 909 playmode-shard-1
  printf 'FAIL  BPlayTests  ==> 1/3 passed\tcases:\tP.B.One\n' > "$GHD/909.playmode-shard-1.txt"
  touch "$GHD/ls.fail"
  run "$SUBJECT" sync
  assert_success
  [ ! -s "$LEDGER" ]
  rm "$GHD/ls.fail"
  run "$SUBJECT" sync
  assert_success
  [ "$(cut -f4 "$LEDGER")" = P.B.One ]
  rm "$SANDBOX/pg/.github/actions/artifact/artifact.py"
  run "$SUBJECT" sync
  assert_failure 2
  assert_output --partial 'artifact lister'
  jq 'del(.trackers["unity-core-playground"].github)' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.tmp" && mv "$PROJECT_MAP_FILE.tmp" "$PROJECT_MAP_FILE"
  run "$SUBJECT" sync
  assert_failure 2
  assert_output --partial 'no github slug'
}
