#!/usr/bin/env bats
# alertmanager-fleet: the probe behind the alertmanager-fleet Sentinel watch. curl is a stub that
# answers the Watchdog query from one fixture and the fleet=fix query from another.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  BIN="$BATS_TEST_DIRNAME/../../.local/bin/alertmanager-fleet"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/curl" <<'EOF'
#!/usr/bin/env bash
# The URL is the last argument; STUB_CURL_FAIL names the query (dog|fleet) that fails like curl -f.
url=${!#}
case "$url" in *alertname%3D%22Watchdog%22*) q=dog ;; *silenced=true*) q=sil ;; *) q=fleet ;; esac
echo "$url" >> "$STUB_URLS"
[ "${STUB_CURL_FAIL-}" != "$q" ] || exit 22
cat "$STUB_DIR/$q.json"
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH" STUB_DIR="$BATS_TEST_TMPDIR" STUB_URLS="$BATS_TEST_TMPDIR/urls"
  export SENTINEL_STATE="$BATS_TEST_TMPDIR/state"; mkdir -p "$SENTINEL_STATE"
  echo '[]' > "$STUB_DIR/dog.json"
  echo '[]' > "$STUB_DIR/fleet.json"; echo '[]' > "$STUB_DIR/sil.json"
}

watchdog() { echo '[{"labels":{"alertname":"Watchdog","severity":"none"},"startsAt":"2026-12-13T00:00:00.123Z"}]' > "$STUB_DIR/dog.json"; }

@test "zero alerts and no Watchdog is unreachable (exit 2), not OK: Prometheus is down (ar-9609)" {
  run "$BIN" --url https://am.example
  assert_failure 2
  assert_output "unreadable: no Watchdog alert on am.example, so Prometheus is not evaluating rules"
}

@test "Watchdog firing and no fleet=fix alert is OK" {
  watchdog
  run "$BIN" --url https://am.example
  assert_success
  assert_output ""
  # The fleet query keeps its filters: unsilenced, uninhibited, fleet=fix, severity not none.
  run grep -c 'silenced=false&inhibited=false&filter=fleet%3D%22fix%22&filter=severity!%3D%22none%22' "$STUB_URLS"
  assert_output 1
  # A silenced or inhibited Watchdog still proves Prometheus sends, so its query filters neither.
  run grep 'Watchdog' "$STUB_URLS"
  assert_output "https://am.example/api/v2/alerts?active=true&filter=alertname%3D%22Watchdog%22"
}

@test "Watchdog firing and a fleet=fix alert trips with its subject, since, systems and page lines" {
  watchdog
  cat > "$STUB_DIR/fleet.json" <<'EOF'
[{"labels":{"alertname":"NodeDiskLow","severity":"warning","fleet":"fix","system":"deploy","job":"node-exporter","instance":"razer-laptop"},"startsAt":"2026-12-13T05:00:00.5Z"},
 {"labels":{"alertname":"NodeDiskCritical","severity":"critical","fleet":"fix","nodename":"mac-mini"},"startsAt":"2026-12-13T06:00:00Z"}]
EOF
  run "$BIN" --url https://am.example
  assert_failure 1
  assert_line --index 0 "NodeDiskCritical mac-mini"
  assert_line --index 1 "NodeDiskLow razer-laptop"
  assert_line "since: 1797138000 NodeDiskLow razer-laptop"
  assert_line "systems: NodeDiskLow=deploy"
  assert_line "page: high"
  assert_line "fleet=fix firing: NodeDiskCritical mac-mini; NodeDiskLow razer-laptop"
}

@test "a kube-state-metrics CronJob alert is named by its cronjob, not the exporter pod (ar-9723)" {
  watchdog
  cat > "$STUB_DIR/fleet.json" <<'EOF'
[{"labels":{"alertname":"HomelabCronJobNotScheduling","severity":"warning","fleet":"fix","cronjob":"freqtrade-futures","namespace":"freqtrade","job":"kube-state-metrics","pod":"kube-prometheus-stack-kube-state-metrics-7c9d8f6b5d-x2k4p"}},
 {"labels":{"alertname":"HomelabCronJobNotScheduling","severity":"warning","fleet":"fix","cronjob":"immich-scenery","namespace":"immich","job":"kube-state-metrics","pod":"kube-prometheus-stack-kube-state-metrics-7c9d8f6b5d-x2k4p"}}]
EOF
  run "$BIN" --url https://am.example
  assert_failure 1
  assert_line --index 0 "HomelabCronJobNotScheduling freqtrade-futures"
  assert_line --index 1 "HomelabCronJobNotScheduling immich-scenery"
  refute_output --partial "kube-state-metrics"
}

@test "a pod alert is named by its workload, so a replacement pod is the same red (ar-13085)" {
  watchdog
  named() {
    jq -n --arg p "$1" '[{labels: {alertname: "CriticalServiceCrashLooping", severity: "warning", fleet: "fix", pod: $p}}]' > "$STUB_DIR/fleet.json"
    run "$BIN" --url https://am.example
    assert_failure 1
    assert_line --index 0 "CriticalServiceCrashLooping $2"
  }
  named traefik-c765c4b5d-xtrwg traefik   # a Deployment's pod
  named agent-x7k2p agent                 # a DaemonSet's, then the one that replaced it
  named agent-m4qzd agent
  # NEGATIVE CONTROLS: a StatefulSet's pod keeps its number, and a plain name its last word
  named loki-0 loki-0
  named node-agent node-agent
}

@test "pods of one workload on one node are one line, and a second node is a second (ar-13352)" {
  watchdog
  # The 2026-12-31 series: KEDA ScaledJob pods, <workload>-<job suffix>-<pod suffix>, and their exporter's labels.
  jq -n '[("sp2xq-t4k9w", "wwb22-7hn5c", "mx2mv-dx8l5") | {labels: {alertname: "ArcRunnerPodPendingOnNode", severity: "warning", fleet: "fix",
      system: "ci", namespace: "arc-runners", node: "msi-b550", job: "kube-state-metrics", instance: "10.42.11.12:8080", pod: "forgejo-runner-\(.)"},
      startsAt: "2026-12-31T23:20:00Z"}]' > "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_failure 1
  assert_line "fleet=fix firing: ArcRunnerPodPendingOnNode forgejo-runner msi-b550"
  assert_equal "$(grep -c '^since: ' <<< "$output")" 1
  # NEGATIVE CONTROL: the same workload stuck on another node is another cause
  jq '. + [.[0] | .labels.node = "deskslim-2"]' "$STUB_DIR/fleet.json" > "$STUB_DIR/f2" && mv "$STUB_DIR/f2" "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_line "fleet=fix firing: ArcRunnerPodPendingOnNode forgejo-runner deskslim-2; ArcRunnerPodPendingOnNode forgejo-runner msi-b550"
}

@test "many jobs waiting in one CI pool are one line, so triage files one red (ar-11295)" {
  watchdog
  # The 2026-12-22 series: nine home-config jobs waiting on the docker pool (ar-11180, ar-11269 to ar-11276).
  printf '%s\n' kustomize-builds ci-disk-prune copies fleet-roster frigate-config-scope prometheus-rules zomboid-scripts build-gallery lint \
    | jq -R '{labels: {alertname: "ForgejoJobQueuedTooLong", severity: "warning", fleet: "fix", system: "ci", repo: "home-config", job_name: ., labels: "docker"}, startsAt: "2026-12-22T10:16:00Z"}' \
    | jq -s . > "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_failure 1
  assert_line --index 0 "ForgejoJobQueuedTooLong docker"
  assert_line --index 1 --regexp '^since: '
  assert_line "fleet=fix firing: ForgejoJobQueuedTooLong docker"
  refute_output --partial "ci-disk-prune"
  # A second label set is a second pool, so a second cause; a host still wins over labels.
  jq '. + [{labels: {alertname: "ForgejoJobQueuedTooLong", severity: "warning", fleet: "fix", repo: "platform", job_name: "Build", labels: "unity"}},
           {labels: {alertname: "ForgejoJobQueuedTooLong", severity: "warning", fleet: "fix", host: "ms-a2", job_name: "x", labels: "docker"}}]' \
    "$STUB_DIR/fleet.json" > "$STUB_DIR/f2" && mv "$STUB_DIR/f2" "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_line "fleet=fix firing: ForgejoJobQueuedTooLong docker; ForgejoJobQueuedTooLong ms-a2; ForgejoJobQueuedTooLong unity"
}

@test "a lone critical, with or without a category, pages high: only an urgent watch is red" {
  watchdog
  for cat in '' ',"category":"cost"'; do
    printf '[{"labels":{"alertname":"BackupVerifyFailed","severity":"critical","fleet":"fix"%s,"job_name":"nas"}}]' "$cat" > "$STUB_DIR/fleet.json"
    run "$BIN" --url https://am.example
    assert_failure 1
    assert_line "page: high"
  done
}

@test "an Alertmanager that does not answer is unreachable, on either query, named without userinfo or path" {
  STUB_CURL_FAIL=dog run "$BIN" --url https://user:secret@am.example/prefix//
  assert_failure 2
  assert_output "unreadable: am.example"
  run head -n1 "$STUB_URLS"
  assert_output --partial "https://user:secret@am.example/prefix/api/v2/alerts?"
  watchdog
  STUB_CURL_FAIL=fleet run "$BIN" --url https://am.example
  assert_failure 2
  assert_output "unreadable: am.example"
}

@test "a body that is no alert list (a proxy's HTML page) is unreachable, not zero alerts" {
  watchdog
  echo '<html>403 Forbidden</html>' > "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_failure 2
  assert_output "unreadable: am.example answered with no alert list"
  echo '{}' > "$STUB_DIR/dog.json"
  run "$BIN" --url https://am.example
  assert_failure 2
  assert_output "unreadable: am.example answered with no alert list"
}

@test "a fleet=fix list jq cannot read (an element that is no object) is unreachable, not zero alerts" {
  watchdog
  echo '[1]' > "$STUB_DIR/fleet.json"
  run "$BIN" --url https://am.example
  assert_failure 2
  assert_line "unreadable: am.example sent an alert list jq could not read"
}

@test "no --url is a usage error, never a read of some default host" {
  run "$BIN"
  assert_failure 64
  assert_output --partial "--url is required"
  run "$BIN" --url
  assert_failure 64
  assert_output --partial "--url needs a value"
  [ ! -e "$STUB_URLS" ]
}

@test "a silenced fleet=fix alert leaves the watch OK, is kept beside the state, and a failed read keeps the record (ar-11354)" {
  watchdog
  echo '[{"labels":{"alertname":"HomeMetricsMissing","fleet":"fix"},"status":{"silencedBy":["s1"]}},{"labels":{"alertname":"Other","fleet":"fix"},"status":{"silencedBy":[]}}]' > "$STUB_DIR/sil.json"
  run "$BIN" --url https://am.example
  assert_success
  assert_output ""
  assert_equal "$(cat "$SENTINEL_STATE/alertmanager-fleet.silenced")" "HomeMetricsMissing"
  STUB_CURL_FAIL=sil run "$BIN" --url https://am.example
  assert_success
  assert_equal "$(cat "$SENTINEL_STATE/alertmanager-fleet.silenced")" "HomeMetricsMissing"
  echo '[]' > "$STUB_DIR/sil.json"
  run "$BIN" --url https://am.example
  assert_success
  [ ! -e "$SENTINEL_STATE/alertmanager-fleet.silenced" ]
}
