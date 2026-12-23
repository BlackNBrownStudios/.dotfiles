#!/usr/bin/env bats
# tests/hosted-busy.sh: the GitHub-hosted job slots this repo's other runs hold, the number the
# weights job takes from CI_HOSTED_CAP. curl is a stub that serves a fixture per API path.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../hosted-busy.sh"
  export GITHUB_REPOSITORY=o/r GH_TOKEN=t GITHUB_API_URL=http://api.test
  API="$BATS_TEST_TMPDIR/api"
  mkdir -p "$API" "$BATS_TEST_TMPDIR/bin"
  # The stub: the last argument is the URL; its path past /repos/o/r/, with / and ? and & as _,
  # names the fixture. A missing fixture is an HTTP 404 (the body goes to -o, the status to -w, as
  # the script asks for them). A file flaky/<fixture> lists the answers to give first, one per line:
  # an HTTP status, or exitN for a curl that fails with exit N. Every call is logged to calls.
  mkdir -p "$API/flaky"
  cat >"$BATS_TEST_TMPDIR/bin/curl" <<EOF
#!/usr/bin/env bash
url=\${!#}
out=/dev/stdout
while [ \$# -gt 1 ]; do
  [ "\$1" != -o ] || out=\$2
  shift
done
name=\$(sed 's|^http://api.test/repos/o/r/||; s|[/?&=]|_|g' <<<"\$url")
echo "\$name" >>"$BATS_TEST_TMPDIR/calls"
flaky=$API/flaky/\$name
if [ -s "\$flaky" ]; then
  answer=\$(head -n 1 "\$flaky")
  sed -i 1d "\$flaky"
  if [[ \$answer == exit* ]]; then
    echo "curl: (\${answer#exit}) failed" >&2
    exit "\${answer#exit}"
  fi
  echo '{"message":"Server Error"}' >"\$out"
  printf %s "\$answer"
  exit 0
fi
f=$API/\$name
if [ -r "\$f" ]; then
  cat "\$f" >"\$out"
  printf 200
else
  echo '{"message":"Not Found"}' >"\$out"
  printf 404
fi
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  # sleep only logs its argument: the backoff is asserted, not waited for.
  printf '#!/usr/bin/env bash\necho "$1" >>"%s/sleeps"\n' "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/sleep"
  chmod +x "$BATS_TEST_TMPDIR/bin/sleep"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# assert_hosted <n>: the first of the four numbers, the hosted jobs
assert_hosted() {
  assert_regex "$output" '^[0-9]+ [0-9]+ [0-9]+ [0-9]+$'
  assert_equal "${output%% *}" "$1"
}

# flaky <fixture name> <answer>...: that call answers each of these first (a status, or exitN)
flaky() {
  local name=$1
  shift
  printf '%s\n' "$@" >>"$API/flaky/$name"
}

# fixture_runs <id>...: the in_progress tests.yml runs; it resets the waiting list to empty, so call
# fixture_queued after it
fixture_runs() {
  jq -cn '[$ARGS.positional[] | {id: tonumber, status: "in_progress"}]' --args "$@" >"$BATS_TEST_TMPDIR/in_progress.json"
  fixture_queued
}

# fixture_queued <id>[@<seconds ago updated>]...: the not-yet-running tests.yml runs, with the
# status GitHub gives them (STATUS, default queued). Both lists are served as the one unfiltered
# list the script reads, with a completed run in it.
fixture_queued() {
  jq -cn --arg s "${STATUS:-queued}" '[$ARGS.positional[] | split("@") | {id: (.[0] | tonumber), status: $s} + (if .[1] then {updated_at: (now - (.[1] | tonumber) | floor | todate)} else {} end)]' --args "$@" >"$BATS_TEST_TMPDIR/queued.json"
  jq -cn --slurpfile a "$BATS_TEST_TMPDIR/in_progress.json" --slurpfile q "$BATS_TEST_TMPDIR/queued.json" '{workflow_runs: ($q[0] + [{id: 900, status: "completed"}] + $a[0])}' >"$API/actions_workflows_tests.yml_runs_per_page_100"
}

# fixture_jobs <run id> <status:label,label>...: that run's jobs
fixture_jobs() {
  local r=$1
  shift
  jq -cn '{jobs: [$ARGS.positional[] | split(":") | {status: .[0], labels: (.[1] | split(","))}]}' --args "$@" >"$API/actions_runs_${r}_jobs_filter_latest_per_page_100"
}

@test "counts the hosted jobs not yet done, queued ones too, in every other running tests.yml run" {
  fixture_runs 1 2 3
  fixture_jobs 1 in_progress:ubuntu-24.04 queued:ubuntu-24.04 completed:ubuntu-24.04 in_progress:self-hosted,linux,light
  fixture_jobs 2 queued:ubuntu-24.04 queued:self-hosted,linux,job-pod
  fixture_jobs 3 in_progress:ubuntu-24.04 in_progress:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 5
  [[ $stderr == *"unknown calls left this hour"* ]]
  # The run itself is skipped: its own shards are what the count sizes.
  run --separate-stderr "$SUBJECT" 3
  assert_success
  assert_hosted 3
}

@test "no run in flight is 0" {
  fixture_runs
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 0
}

@test "a failed call fails the count, never a guess" {
  fixture_runs 1 2
  fixture_jobs 1 in_progress:ubuntu-24.04
  # Run 2's jobs are missing, so its call fails.
  run --separate-stderr "$SUBJECT"
  assert_failure
  assert_output ''
  # Negative control: with its jobs there the same count passes; then the run list fails.
  fixture_jobs 2 queued:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 2
  rm "$API/actions_workflows_tests.yml_runs_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

@test "a transient 5xx on a call is retried with doubling backoff, and the count is still right" {
  fixture_runs 1 2
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_jobs 2 queued:ubuntu-24.04 queued:ubuntu-24.04
  # The 35 s outage of 2026-12-09: the run list answers 502 three times, then a dropped connection
  # (2+4+8+16 = 30 s of waits), run 2's jobs a 503, a 429 and a curl timeout (exit 28).
  flaky actions_workflows_tests.yml_runs_per_page_100 502 502 502 exit56
  flaky actions_runs_2_jobs_filter_latest_per_page_100 503 429 exit28
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 3
  [[ $stderr == *"retrying in 2s"* ]]
  # The waits of the two calls, 4 + 3 of them, each walk the doubling schedule from 2 s.
  [ "$(sort -n "$BATS_TEST_TMPDIR/sleeps" | uniq -c | awk '{printf "%s:%s ", $2, $1}')" = "2:2 4:2 8:2 16:1 " ] || fail "waits: $(paste -sd, "$BATS_TEST_TMPDIR/sleeps")"
  [ "$(grep -c '^actions_workflows_tests.yml_runs_per_page_100' "$BATS_TEST_TMPDIR/calls")" = 5 ]
}

@test "a 5xx that outlasts the schedule fails the count after the five waits, 2 4 8 16 32" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  flaky actions_workflows_tests.yml_runs_per_page_100 502 502 502 502 502 502 502
  run --separate-stderr "$SUBJECT"
  assert_failure
  assert_output ''
  [ "$(paste -sd, "$BATS_TEST_TMPDIR/sleeps")" = 2,4,8,16,32 ]
  [[ $stderr == *"giving up"* ]]
}

# fixture_attempts <id>=<attempt>...: puts run_attempt on those runs of the list
fixture_attempts() {
  local f=$API/actions_workflows_tests.yml_runs_per_page_100
  jq -c '($ARGS.positional | map(split("=") | {key: .[0], value: (.[1] | tonumber)}) | from_entries) as $a
    | .workflow_runs |= map(if $a[.id | tostring] then .run_attempt = $a[.id | tostring] else . end)' "$f" --args "$@" >"$f.new"
  mv "$f.new" "$f"
}

# fixture_page <run id> <page> <total> <status:label>...: one page of a re-run's jobs
fixture_page() {
  local name="actions_runs_${1}_jobs_filter_latest_per_page_25" total=$3
  [ "$2" = 1 ] || name+="_page_$2"
  shift 3
  jq -cn --argjson t "$total" '{total_count: $t, jobs: [$ARGS.positional[] | split(":") | {status: .[0], labels: [.[1]]}]}' --args "$@" >"$API/$name"
}

# hc-2328, 2026-12-22: GitHub answered 502 to the 100-job page of re-runs 51115915818 and 51103042548.
@test "a re-run's jobs are read in small pages, every page counted" {
  fixture_runs 1 2
  fixture_attempts 2=2
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_page 2 1 51 in_progress:ubuntu-24.04 completed:ubuntu-24.04
  fixture_page 2 2 51 queued:ubuntu-24.04
  fixture_page 2 3 51 queued:ubuntu-24.04 queued:self-hosted
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 4
  # The first attempt is still one call, and nothing asks for the re-run's 100-job page.
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_line actions_runs_1_jobs_filter_latest_per_page_100
  refute_line actions_runs_2_jobs_filter_latest_per_page_100
  refute_line actions_runs_2_jobs_filter_latest_per_page_25_page_4
}

@test "jobs a re-run creates while its pages are read are counted too" {
  fixture_runs 2
  fixture_attempts 2=2
  fixture_page 2 1 40 in_progress:ubuntu-24.04
  fixture_page 2 2 60 queued:ubuntu-24.04
  fixture_page 2 3 60 queued:ubuntu-24.04 queued:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 4
}

@test "one run GitHub cannot list is left out with a warning, and the others still count" {
  fixture_runs 1 2
  fixture_jobs 1 in_progress:ubuntu-24.04 queued:ubuntu-24.04
  fixture_jobs 2 in_progress:ubuntu-24.04
  flaky actions_runs_2_jobs_filter_latest_per_page_100 502 502 502 exit92 502 502
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 2
  [[ $stderr == *"::warning::hosted-busy.sh: run 2 could not be read"* ]]
  # Negative control: readable, it is counted and nothing warns.
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 3
  [[ $stderr != *"::warning::"* ]]
}

@test "more runs unreadable than read fails the count, never a guess near 0" {
  fixture_runs 1 2 3
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_jobs 2 in_progress:ubuntu-24.04
  fixture_jobs 3 completed:ubuntu-24.04
  flaky actions_runs_1_jobs_filter_latest_per_page_100 502 502 502 502 502 502
  flaky actions_runs_2_jobs_filter_latest_per_page_100 502 502 502 502 502 502
  run --separate-stderr "$SUBJECT"
  assert_failure
  assert_output ''
  [[ $stderr == *"2 of the 3 live runs could not be read"* ]]
}

@test "a status that is not transient fails at once, with no wait" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  flaky actions_workflows_tests.yml_runs_per_page_100 403
  run --separate-stderr "$SUBJECT"
  assert_failure
  [ ! -e "$BATS_TEST_TMPDIR/sleeps" ]
  [ "$(wc -l <"$BATS_TEST_TMPDIR/calls")" = 1 ]
  # The API's own message is in the log, so a 403 for a lost permission reads as one.
  [[ $stderr == *"returned 403: Server Error"* ]]
}

@test "a curl failure that is not a network one (a bad certificate) fails at once, with no wait" {
  fixture_runs 1
  flaky actions_workflows_tests.yml_runs_per_page_100 exit60
  run --separate-stderr "$SUBJECT"
  assert_failure
  [ ! -e "$BATS_TEST_TMPDIR/sleeps" ]
  [[ $stderr == *"curl exit 60, not retried"* ]]
}

@test "no retry starts past the deadline" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  flaky actions_workflows_tests.yml_runs_per_page_100 502
  HOSTED_BUSY_DEADLINE_S=1 run --separate-stderr "$SUBJECT"
  assert_failure
  [ ! -e "$BATS_TEST_TMPDIR/sleeps" ]
}

# tests.yml passes what the weights job's guard leaves, which a slow pick can spend (ar-8947).
@test "a deadline already spent makes no call and fails the count" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  for d in 0 -20; do
    rm -f "$BATS_TEST_TMPDIR/calls"
    HOSTED_BUSY_DEADLINE_S=$d run --separate-stderr "$SUBJECT"
    assert_failure
    [ ! -e "$BATS_TEST_TMPDIR/calls" ]
    [[ $stderr == *"deadline has passed"* ]]
  done
}

# A down API holds the weights job, and every shard behind it, at most 90 s, however much the guard
# leaves. Bash takes SECONDS from the environment, so the time already spent is set, not slept.
@test "the count gives up by 90 s even when the caller leaves more" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  SECONDS=91 HOSTED_BUSY_DEADLINE_S=270 run --separate-stderr "$SUBJECT"
  assert_failure
  [ ! -e "$BATS_TEST_TMPDIR/calls" ]
  [[ $stderr == *"the 90s deadline has passed"* ]]
  SECONDS=80 HOSTED_BUSY_DEADLINE_S=270 run --separate-stderr "$SUBJECT"
  assert_success
}

# fixture_named <run id> <name:status:conclusion:id>...: that run's jobs by name, each on the runner
# tests.yml gives it: queue-bin (fleet front binaries) on $FRONTS_ON, hosted unless a test says
# otherwise, the rest on the pool
fixture_named() {
  local r=$1
  shift
  jq -cn '{jobs: [$ARGS.positional[] | split(":") | {name: .[0], status: .[1], conclusion: (.[2] | if . == "" then null else . end), id: (.[3] | tonumber), labels: [if .[0] == "fleet front binaries" then (env.FRONTS_ON // "ubuntu-24.04") else "self-hosted" end]}]}' --args "$@" >"$API/actions_runs_${r}_jobs_filter_latest_per_page_100"
}

# fixture_notice <job id> <hosted count>: that weights job's "hosted shards" annotation
fixture_notice() {
  jq -cn --arg n "$2" '[{annotation_level: "notice", title: "a warning"}, {annotation_level: "notice", title: "hosted shards", message: $n}]' >"$API/check-runs_${1}_annotations_per_page_100"
}

@test "a run whose weights job planned its shards but whose fast jobs do not exist yet counts its hosted shards notice" {
  # Run 48212092763 (2026-12-09) counted 16 free while 48212213827's 33 hosted shards waited behind
  # queue-bin, unlisted, and 9 of its own waited over two minutes.
  fixture_runs 1 2 3 4 5 6
  fixture_named 1 "shard weights:completed:success:11" "fleet front binaries:in_progress::12"
  fixture_notice 11 33
  # Run 2's fast jobs exist: its shards are counted by their labels, never its notice too.
  fixture_jobs 2 queued:ubuntu-24.04 in_progress:ubuntu-24.04
  jq '.jobs += [{name: "shard weights", status: "completed", conclusion: "success", id: 21, labels: ["self-hosted"]}, {name: "fast tier (unit 1/2)", status: "queued", labels: ["self-hosted"]}]' \
    "$API/actions_runs_2_jobs_filter_latest_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_runs_2_jobs_filter_latest_per_page_100"
  # Run 3's weights still runs with its notice out, run 6's before its notice (0), and run 4's fast
  # was skipped (its template name).
  fixture_named 3 "shard weights:in_progress::31"
  fixture_notice 31 5
  fixture_named 6 "shard weights:in_progress::61"
  jq -cn '[]' >"$API/check-runs_61_annotations_per_page_100"
  fixture_named 4 "shard weights:completed:success:41" 'fast tier (${{ matrix.tier }} ${{ matrix.shard }}):completed:skipped:42'
  # Run 5's list is cut at 100 jobs, so its fast jobs are past the page: its notice is not read.
  fixture_named 5 "shard weights:completed:success:51"
  jq '.total_count = 101' "$API/actions_runs_5_jobs_filter_latest_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_runs_5_jobs_filter_latest_per_page_100"
  # Run 1's 33 and its queue-bin, run 2's two, run 3's five.
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 41
  # Negative control: before the notice (a workflow from before it), the run plans unseen.
  jq -cn '[]' >"$API/check-runs_11_annotations_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 8
  # A failed annotations read fails the count, as any call does.
  rm "$API/check-runs_11_annotations_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

@test "a run GitHub lists as queued between jobs counts its planned hosted shards" {
  # Run 48226349678 (2026-12-09 04:11Z) read 0 busy while 48226006039, its weights done and its
  # next jobs waiting on the pool, was listed as queued with 39 hosted shards planned.
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_queued 2@60 3 1 4@90000
  # Run 4 has not moved in 25 hours, past what GitHub lets a job wait: stuck, so its notice is not read.
  fixture_named 4 "shard weights:completed:success:41" "fleet front binaries:completed:success:42"
  fixture_notice 41 30
  # Run 2 is between queue-bin, done, and its fast jobs, not created yet.
  fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:completed:success:22"
  fixture_notice 21 39
  # Run 3 has started no job: it holds nothing.
  jq -cn '{jobs: []}' >"$API/actions_runs_3_jobs_filter_latest_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  # Run 1 is listed as in_progress and as queued (a duplicate id the API never returns; this only
  # exercises the dedup) and counts once.
  assert_hosted 40
  # The skipped run is skipped whatever its status.
  run --separate-stderr "$SUBJECT" 2
  assert_success
  assert_hosted 1
  # Negative control: no longer waiting, run 2 plans unseen.
  fixture_queued 3
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 1
  # A failed run list fails the count, as any call does.
  rm "$API/actions_workflows_tests.yml_runs_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

@test "a run whose queue-bin job waits for a hosted runner counts its planned shards, which wait for the same slots" {
  # queue-bin runs hosted alone, so it waits only when hosted is full. On the pool, where it ran
  # before ar-11145, it waited hours with hosted idle, and the count left these runs out (run
  # 48911605901 read 222 busy of the cap 60 with no hosted job queued or running, ar-9179).
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_queued 2@4620 3@60
  fixture_named 3 "shard weights:completed:success:31" "fleet front binaries:queued::32"
  fixture_notice 31 37
  fixture_notice 21 39
  # Run 1's job, run 3's queue-bin and 37 shards, run 2's queue-bin and 39, whatever status GitHub
  # gives a job not yet running, and the same once it runs.
  for s in queued waiting pending requested blocked in_progress; do
    fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:$s::22"
    run --separate-stderr "$SUBJECT"
    assert_success
    assert_hosted 79
  done
  # Whatever status GitHub gives the run itself while it waits (waiting, pending, requested).
  for s in waiting pending requested; do
    STATUS=$s fixture_queued 2@4620 3@60
    run --separate-stderr "$SUBJECT"
    assert_success
    assert_hosted 79
  done
  # Done, or not created yet (image still building on the light pool), queue-bin holds no slot of its
  # own and the planned shards still count.
  for s in completed:success: completed:skipped:; do
    fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:${s}22"
    run --separate-stderr "$SUBJECT"
    assert_success
    assert_hosted 78
  done
  fixture_named 2 "shard weights:completed:success:21"
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 78
}

@test "a run whose queue-bin job waits at home holds no hosted slot until queue-bin runs" {
  # A run planned before ar-11145 moved the job. At 2026-12-23 00:25Z seven such runs had planned 175
  # hosted shards that held none of the cap's 60 slots.
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_queued 2@60
  fixture_notice 21 39
  for s in queued waiting pending requested blocked; do
    FRONTS_ON=job-pod fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:$s::22"
    run --separate-stderr "$SUBJECT"
    assert_success
    assert_hosted 1
  done
  # Negative control: once it runs, or is done, its run's planned shards count.
  for s in in_progress:: completed:success:; do
    FRONTS_ON=job-pod fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:${s}22"
    run --separate-stderr "$SUBJECT"
    assert_success
    assert_hosted 40
  done
}

# fixture_notices <job id> <hosted count> <pool count> [<home set>]: that weights job's shard notices
fixture_notices() {
  jq -cn --arg h "$2" --arg p "$3" --arg s "${4-}" '[{title: "hosted shards", message: $h}, {title: "pool shards", message: $p}, (select($s != "") | {title: "home set", message: $s})] | map(. + {annotation_level: "notice"})' >"$API/check-runs_${1}_annotations_per_page_100"
}

@test "the home line: jobs waiting and jobs running on any runner but hosted, planned pool shards apart" {
  fixture_runs 1 2 3
  fixture_jobs 1 in_progress:ubuntu-24.04 queued:ubuntu-24.04 completed:self-hosted,light in_progress:self-hosted,light queued:self-hosted,light
  export FRONTS_ON=self-hosted
  # Run 2 planned 30 hosted and 18 pool shards, none created yet, with its queue-bin queued: its 18
  # pool shards wait at home and its 30 hosted ones hold no slot (ar-9179).
  fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:queued::22"
  fixture_notices 21 30 18
  # Run 3's fast jobs exist: their labels count, its notices are not read.
  fixture_named 3 "shard weights:completed:success:31" "fast tier (unit 1/2):queued::32" "fast tier (unit 2/2):in_progress::33"
  fixture_notices 31 99 99
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output "2 3 2 18"
  # Queue-bin running: run 2's hosted shards hold slots, and queue-bin itself runs instead of waiting.
  fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:in_progress::22"
  run --separate-stderr "$SUBJECT"
  assert_output "32 2 3 18"
  # The skipped run is skipped on both sides.
  run --separate-stderr "$SUBJECT" 2
  assert_output "2 2 2 0"
  # A job with no labels yet is on neither side: it may land on hosted.
  jq '.jobs += [{status: "queued", labels: []}]' "$API/actions_runs_1_jobs_filter_latest_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_runs_1_jobs_filter_latest_per_page_100"
  run --separate-stderr "$SUBJECT" 2
  assert_output "2 2 2 0"
}

@test "home jobs that only wait for their pod to start count as planned, not as a line, and another runner set's backlog is none either" {
  local list="$API/actions_runs_1_jobs_filter_latest_per_page_100"
  fixture_runs 1
  # home <seconds queued>: one shard running, one queued that long, and a rust job queued for an hour
  home() {
    jq -cn --arg age "$1" '(now - ($age | tonumber) | todate) as $q | (now - 3600 | todate) as $h | {jobs: [
      {status: "in_progress", created_at: $h, labels: ["self-hosted", "job-pod"]},
      {status: "queued", created_at: $q, labels: ["self-hosted", "job-pod"]},
      {status: "queued", created_at: $h, labels: ["self-hosted", "rust-4core"]}]}' >"$list"
  }
  export HOME_LABELS='["self-hosted","job-pod"]'
  home 30
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output "0 0 1 1"
  home 600
  run --separate-stderr "$SUBJECT"
  assert_output "0 1 1 0"
  # Negative control: with no set named, the rust job is in the line and its hour makes one.
  home 30
  HOME_LABELS= run --separate-stderr "$SUBJECT"
  assert_output "0 2 1 0"
}

@test "planned home shards are counted even when every listed home job is only a pod starting" {
  export HOME_LABELS='["self-hosted","job-pod"]'
  fixture_runs 1 2
  jq -cn '{jobs: [{status: "queued", created_at: (now - 30 | todate), labels: ["self-hosted", "job-pod"]}]}' >"$API/actions_runs_1_jobs_filter_latest_per_page_100"
  fixture_named 2 "shard weights:completed:success:21"
  fixture_notices 21 4 51
  run --separate-stderr "$SUBJECT"
  assert_success
  # The starting job counts with them, none as waiting: tests/shard.sh reads waiting jobs with none running as a pool that is not moving.
  assert_output "4 0 0 52"
  # A listed job past STUCK_S: it is a line, and the planned shards stay their own number.
  jq -cn '{jobs: [{status: "queued", created_at: (now - 600 | todate), labels: ["self-hosted", "job-pod"]}]}' >"$API/actions_runs_1_jobs_filter_latest_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_output "4 1 0 51"
}

@test "a run's planned home shards are counted only for the runner set they will take" {
  local pr='["self-hosted","job-pod"]' queue='["self-hosted","job-pod-queue"]'
  fixture_runs 1 2 3
  fixture_named 1 "shard weights:completed:success:11"
  fixture_named 2 "shard weights:completed:success:21"
  fixture_named 3 "shard weights:completed:success:31"
  fixture_notices 11 1 40 "$pr"
  fixture_notices 21 2 7 "$queue"
  # Run 3 names no set (a workflow from before the notice): it counts toward both.
  fixture_notices 31 3 100
  HOME_LABELS=$pr run --separate-stderr "$SUBJECT"
  assert_success
  assert_output "6 0 0 140"
  HOME_LABELS=$queue run --separate-stderr "$SUBJECT"
  assert_output "6 0 0 107"
  HOME_LABELS= run --separate-stderr "$SUBJECT"
  assert_output "6 0 0 147"
}

@test "a run is read from one list, so one that moves between queued and in_progress is never missed" {
  # Run 48630138495 (2026-12-10 19:38Z) read 31 of 68 and missed 48630299067's 37 planned shards:
  # its queue-bin job started 8 s before, so the run left the queued list between the two status
  # lists the count then read (one list per status). One unfiltered list is one snapshot: a run is in it whatever its
  # status, and a completed run (id 900 in the fixture) holds nothing.
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_queued 2@5
  fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:in_progress::22"
  fixture_notice 21 37
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 39
  [ "$(grep -c '^actions_workflows_tests.yml_runs' "$BATS_TEST_TMPDIR/calls")" = 1 ]
  [ "$(grep -c '^actions_workflows_tests.yml_runs_per_page_100$' "$BATS_TEST_TMPDIR/calls")" = 1 ]
  [ ! -e "$API/actions_runs_900_jobs_filter_latest_per_page_100" ]
}

@test "a cut run list whose oldest run is still live says so on stderr" {
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  [[ $stderr != *"may be unseen"* ]]
  jq '.total_count = 101 | .workflow_runs = [{id: 1, status: "in_progress"}]' "$API/actions_workflows_tests.yml_runs_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_workflows_tests.yml_runs_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_hosted 1
  [[ $stderr == *"older waiting run may be unseen"* ]]
}

@test "the job names and notice title the count reads are tests.yml's" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  grep -qxF '    name: shard weights' "$wf" || fail "the weights job is not named 'shard weights'"
  grep -qF '    name: fast tier (${{ matrix.tier }} ${{ matrix.shard }})' "$wf" || fail "the fast job's name does not start 'fast tier ('"
  grep -qxF '    name: fleet front binaries' "$wf" || fail "the queue-bin job is not named 'fleet front binaries'"
  grep -qF '::notice title=hosted shards::' "$wf" || fail "the weights job puts no 'hosted shards' notice"
  grep -qF '::notice title=pool shards::' "$wf" || fail "the weights job puts no 'pool shards' notice"
  grep -qF '::notice title=home set::' "$wf" || fail "the weights job puts no 'home set' notice"
  grep -qE '^ +checks: read' "$wf" || fail "the weights job cannot read check-run annotations"
}
