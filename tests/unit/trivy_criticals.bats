#!/usr/bin/env bats
# trivy-criticals: only critical CVEs with a fixed version count, each image and CVE once, the
# bound trips above it, and reports that cannot be read, or a live workload with no current
# report, are never read as all clear.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # kubectl logs its arguments and answers from $SANDBOX/<resource>.json; a missing file is an
  # unreachable cluster
  cat > "$SANDBOX/bin/kubectl" <<KUBECTL
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/kubectl.log"
for a; do case "\$a" in
  vulnerabilityreports) cat "$SANDBOX/reports.json" 2>/dev/null; exit ;;
  replicasets,statefulsets,daemonsets,cronjobs) cat "$SANDBOX/workloads.json" 2>/dev/null; exit ;;
  deployment) cat "$SANDBOX/operator.json" 2>/dev/null; exit ;;
esac; done
exit 1
KUBECTL
  chmod +x "$SANDBOX/bin/kubectl"
  echo '{"items":[]}' > "$SANDBOX/workloads.json"
  echo '{"spec":{"template":{"spec":{"containers":[{"name":"trivy-operator","env":[{"name":"OPERATOR_EXCLUDE_NAMESPACES","value":"kube-*,trivy-system"},{"name":"OPERATOR_TARGET_NAMESPACES"}]}]}}}}' > "$SANDBOX/operator.json"
}

# report <repository> <tag> <vulnerability json objects...>; OWNER="<kind> <ns> <name>" labels it
report() {
  local repo="$1" tag="$2"; shift 2
  local kind ns name
  read -r kind ns name <<<"${OWNER:-Deployment default app}"
  local IFS=,
  printf '{"metadata":{"labels":{"trivy-operator.resource.kind":"%s","trivy-operator.resource.namespace":"%s","trivy-operator.resource.name":"%s"}},"report":{"registry":{"server":"ghcr.io"},"artifact":{"repository":"%s","tag":"%s","digest":"sha256:d"},"vulnerabilities":[%s]}}' "$kind" "$ns" "$name" "$repo" "$tag" "$*"
}
# vuln <id> <severity> <fixedVersion, empty for none>
vuln() { printf '{"vulnerabilityID":"%s","severity":"%s","fixedVersion":"%s"}' "$1" "$2" "$3"; }
reports() { local IFS=,; printf '{"items":[%s]}' "$*" > "$SANDBOX/reports.json"; }
# workload <kind> <ns> <name> <replicas> <container> <image>: a ReplicaSet or StatefulSet, a DaemonSet
# (its replicas as desiredNumberScheduled), or a CronJob (replicas 0 is suspended)
workload() {
  local kind="$1" ns="$2" name="$3" n="$4" pod
  pod="$(printf '{"spec":{"containers":[{"name":"%s","image":"%s"}]}}' "$5" "$6")"
  case "$kind" in
    CronJob) printf '{"kind":"CronJob","metadata":{"namespace":"%s","name":"%s"},"spec":{"suspend":%s,"jobTemplate":{"spec":{"template":%s}}}}' "$ns" "$name" "$([ "$n" = 0 ] && echo true || echo false)" "$pod" ;;
    DaemonSet) printf '{"kind":"DaemonSet","metadata":{"namespace":"%s","name":"%s"},"spec":{"template":%s},"status":{"desiredNumberScheduled":%s}}' "$ns" "$name" "$pod" "$n" ;;
    *) printf '{"kind":"%s","metadata":{"namespace":"%s","name":"%s"},"spec":{"replicas":%s,"template":%s}}' "$kind" "$ns" "$name" "$n" "$pod" ;;
  esac
}
workloads() { local IFS=,; printf '{"items":[%s]}' "$*" > "$SANDBOX/workloads.json"; }
# report() labels the container "app"
owned() { printf '%s' "$1" | jq -c --arg c "${2:-app}" '.metadata.labels["trivy-operator.container.name"] = $c'; }

@test "only criticals with a fix count; high and no-fix ones do not" {
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-2 CRITICAL '')" "$(vuln CVE-3 HIGH 2.0)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 1
  assert_success
  assert_line --index 0 '   1 fixable  ghcr.io/app/a:1.0'
  assert_line --index 1 'Fixable critical CVEs on home-k3s: 1 in 1 images (bound 1); 1 more have no fix'
}

@test "an image in two workloads and a CVE in two packages count once" {
  local a; a="$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-1 CRITICAL '')" "$(vuln CVE-4 CRITICAL 3)")"
  reports "$a" "$a" "$(report app/b 2.0 "$(vuln CVE-1 CRITICAL 1.1)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
  assert_output '   2 fixable  ghcr.io/app/a:1.0
   1 fixable  ghcr.io/app/b:2.0
Fixable critical CVEs on home-k3s: 3 in 2 images; 0 more have no fix'
}

@test "above the bound trips, with the totals on the last line" {
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-4 CRITICAL 3)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 1
  assert_failure 1
  assert_line --index -1 'Fixable critical CVEs on home-k3s: 2 in 1 images (bound 1); 0 more have no fix'
}

@test "no criticals at all is zero, not an error" {
  reports "$(report app/a 1.0)"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 0
  assert_success
  assert_output 'Fixable critical CVEs on home-k3s: 0 in 0 images (bound 0); 0 more have no fix'
}

@test "reports that cannot be read exit 2, never all clear" {
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 0
  assert_failure 2
  assert_output 'Trivy vulnerability reports on home-k3s could not be read'
  echo 'not json' > "$SANDBOX/reports.json"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 0
  assert_failure 2
}

@test "a bound that is not a count, or a flag with no value, is a usage error" {
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max lots
  assert_failure 64
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max
  assert_failure 64
}

@test "a ReplicaSet scaled to 0 runs nothing and does not count" {
  workloads "$(workload ReplicaSet ns old 0 app ghcr.io/app/a:1.0)" "$(workload ReplicaSet ns live 1 app ghcr.io/app/a:2.0)"
  reports "$(owned "$(OWNER='ReplicaSet ns old' report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)")")" \
          "$(owned "$(OWNER='ReplicaSet ns live' report app/a 2.0 "$(vuln CVE-4 CRITICAL 3)")")" \
          "$(OWNER='CronJob ns old' report app/c 1.0 "$(vuln CVE-5 CRITICAL 3)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
  assert_output '   1 fixable  ghcr.io/app/a:2.0
   1 fixable  ghcr.io/app/c:1.0
Fixable critical CVEs on home-k3s: 2 in 2 images; 0 more have no fix'
}

@test "--context picks the cluster, and an image with no tag is named by its digest" {
  reports '{"report":{"registry":{"server":"ghcr.io"},"artifact":{"repository":"app/a","digest":"sha256:d"},"vulnerabilities":[{"vulnerabilityID":"CVE-1","severity":"CRITICAL","fixedVersion":"1"}]}}'
  run "$REPO_ROOT/.local/bin/trivy-criticals" --context other
  assert_success
  assert_line --index 0 '   1 fixable  ghcr.io/app/a@sha256:d'
  assert_line --index 1 'Fixable critical CVEs on other: 1 in 1 images; 0 more have no fix'
  run grep -c -- '--context other .* get vulnerabilityreports -A -o json' "$SANDBOX/kubectl.log"
  assert_output 1
}

@test "a live workload with no report is named, and the count is short: exit 2 under the bound" {
  workloads "$(workload StatefulSet db pg 1 pg ghcr.io/app/pg:17)" \
            "$(workload DaemonSet ns agent 2 agent ghcr.io/app/agent:1)"
  reports "$(owned "$(OWNER='StatefulSet db pg' report app/pg 17 "$(vuln CVE-1 CRITICAL 1.1)")" pg)"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 5
  assert_failure 2
  assert_output '   1 fixable  ghcr.io/app/pg:17
unreadable  ns/DaemonSet/agent  ghcr.io/app/agent:1
Fixable critical CVEs on home-k3s: 1 in 1 images (bound 5); 0 more have no fix
unreadable: 1 workloads on home-k3s have no current Trivy report, so the count is short'
}

@test "a report for an older tag of the image a workload runs now counts as missing" {
  workloads "$(workload StatefulSet db pg 1 pg postgres:17.2)"
  reports "$(owned "$(OWNER='StatefulSet db pg' report library/postgres 17.1)" pg)"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_failure 2
  assert_line --index 0 'unreadable  db/StatefulSet/pg  postgres:17.2'
  # the same tag, named the Docker Hub way in the spec, is current
  reports "$(owned "$(OWNER='StatefulSet db pg' report library/postgres 17.2)" pg)"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
}

@test "idle workloads and excluded namespaces, globs too, need no report" {
  workloads "$(workload ReplicaSet ns old 0 app ghcr.io/app/a:1.0)" "$(workload StatefulSet ns off 0 app ghcr.io/app/b:1)" \
            "$(workload DaemonSet ns none 0 app ghcr.io/app/c:1)" "$(workload CronJob ns paused 0 app ghcr.io/app/d:1)" \
            "$(workload ReplicaSet trivy-system scanner 1 app ghcr.io/app/e:1)" "$(workload DaemonSet kube-system cni 1 app ghcr.io/app/f:1)" \
            "$(workload DaemonSet kubex system 1 app ghcr.io/app/g:1)"
  reports
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 0
  assert_failure 2
  assert_output 'unreadable  kubex/DaemonSet/system  ghcr.io/app/g:1
Fixable critical CVEs on home-k3s: 0 in 0 images (bound 0); 0 more have no fix
unreadable: 1 workloads on home-k3s have no current Trivy report, so the count is short'
}

@test "a digest-pinned image matches its report, whose tag carries the repository" {
  workloads "$(workload CronJob ns backup 1 app ghcr.io/app/a:1.0@sha256:abc)"
  reports "$(owned "$(OWNER='CronJob ns backup' report app/a app/a:1.0)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
}

@test "a digest-pinned image counts under its plain tag, once beside the same tag unpinned" {
  reports "$(report app/a app/a:1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-2 CRITICAL 2)")" \
    "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-3 CRITICAL 3)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
  assert_output '   3 fixable  ghcr.io/app/a:1.0
Fixable critical CVEs on home-k3s: 3 in 1 images; 0 more have no fix'
}

@test "a short count already above the bound trips, exit 1, not unreadable" {
  workloads "$(workload ReplicaSet ns web 1 app ghcr.io/app/web:1)" "$(workload ReplicaSet ns api 1 app ghcr.io/app/api:1)"
  reports "$(owned "$(OWNER='ReplicaSet ns web' report app/web 1 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-2 CRITICAL 2)")")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 1
  assert_failure 1
  assert_line 'unreadable  ns/ReplicaSet/api  ghcr.io/app/api:1'
  refute_line --regexp '^unreadable: '
}

@test "workloads or the operator's settings that cannot be read exit 2" {
  reports
  rm "$SANDBOX/operator.json"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_failure 2
  assert_output 'Trivy vulnerability reports on home-k3s could not be read'
}

@test "an operator with no exclude list, or a report in an excluded namespace, never reads as counted" {
  reports "$(OWNER='ReplicaSet kube-system old' report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_success
  assert_output 'Fixable critical CVEs on home-k3s: 0 in 0 images; 0 more have no fix'
  echo '{"spec":{"template":{"spec":{"containers":[{"name":"trivy-operator","env":[]}]}}}}' > "$SANDBOX/operator.json"
  run "$REPO_ROOT/.local/bin/trivy-criticals"
  assert_failure 2
  assert_line --index -1 'Trivy vulnerability reports on home-k3s could not be read'
}

# manifest <bound>: a watch manifest whose expect_cmd carries the bound
manifest() { printf 'name: w\nexpect_cmd: trivy-criticals --max %s\nexpect_exit: 0\n' "$1" > "$SANDBOX/w.yaml"; }

@test "--ratchet lowers the manifest's bound to a complete count, and leaves the rest of it alone" {
  manifest 9
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-4 CRITICAL 3)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_success
  assert_line 'Fixable critical CVEs on home-k3s: 2 in 1 images (bound 9); 0 more have no fix'
  assert_line --index -1 "ratchet: bound 9 -> 2 in $SANDBOX/w.yaml"
  run cat "$SANDBOX/w.yaml"
  assert_output 'name: w
expect_cmd: trivy-criticals --max 2
expect_exit: 0'
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_success
  assert_line --index -1 'ratchet: the count is at the bound, so it stays 2'
}

@test "--ratchet never sets the bound from a short count: a missing report exits 2 and the bound stays" {
  manifest 9
  workloads "$(workload StatefulSet db pg 1 pg ghcr.io/app/pg:17)" \
            "$(workload ReplicaSet nvr frigate 1 app ghcr.io/app/frigate:1)"
  reports "$(owned "$(OWNER='StatefulSet db pg' report app/pg 17 "$(vuln CVE-1 CRITICAL 1.1)")" pg)"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_failure 2
  assert_line 'unreadable  nvr/ReplicaSet/frigate  ghcr.io/app/frigate:1'
  assert_line --index -1 'ratchet: a short count never sets the bound, so it stays 9; run it again once those reports exist'
  run grep -c '^expect_cmd: trivy-criticals --max 9$' "$SANDBOX/w.yaml"
  assert_output 1
}

# rolled <seconds ago> <workload json>: stamps when its pods last changed, the way each kind shows it;
# an edited workload is older than its edit, and the controller writes its status all the time
rolled() {
  jq -c --argjson ago "$1" '(now - $ago | floor | todate) as $t | (now | floor | todate) as $now
    | if .kind == "ReplicaSet" then .metadata.creationTimestamp = $t
      else .metadata += {creationTimestamp: "2026-01-01T00:00:00Z",
                         managedFields: [{time: $t}, {time: $now, subresource: "status"}]} end' <<<"$2"
}

@test "a workload that just rolled is pending, not unreadable: exit 0 under the bound" {
  workloads "$(rolled 300 "$(workload ReplicaSet ns web 1 app ghcr.io/app/web:2)")" \
            "$(rolled 300 "$(workload CronJob ns nightly 1 app ghcr.io/app/job:2)")"
  reports
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 5
  assert_success
  assert_output 'pending  ns/CronJob/nightly  ghcr.io/app/job:2
pending  ns/ReplicaSet/web  ghcr.io/app/web:2
Fixable critical CVEs on home-k3s: 0 in 0 images (bound 5); 0 more have no fix'
  # without the flag kubectl leaves out the edit times a CronJob is dated by
  run grep -c -- '--show-managed-fields' "$SANDBOX/kubectl.log"
  assert_output 1
}

@test "a workload still without a report after a repair cycle is unreadable, a fresh status write or not" {
  workloads "$(rolled 7300 "$(workload ReplicaSet ns web 1 app ghcr.io/app/web:2)")" \
            "$(rolled 7300 "$(workload CronJob ns nightly 1 app ghcr.io/app/job:2)")" \
            "$(rolled 300 "$(workload ReplicaSet ns new 1 app ghcr.io/app/new:1)")"
  reports
  run "$REPO_ROOT/.local/bin/trivy-criticals" --max 5
  assert_failure 2
  assert_line 'unreadable  ns/ReplicaSet/web  ghcr.io/app/web:2'
  assert_line 'unreadable  ns/CronJob/nightly  ghcr.io/app/job:2'
  assert_line 'pending  ns/ReplicaSet/new  ghcr.io/app/new:1'
  assert_line --index -1 'unreadable: 2 workloads on home-k3s have no current Trivy report, so the count is short'
}

@test "--ratchet never sets the bound while a workload is pending" {
  manifest 9
  workloads "$(rolled 300 "$(workload ReplicaSet ns web 1 app ghcr.io/app/web:2)")"
  reports
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_failure 2
  assert_line --index -1 'ratchet: 1 workloads just rolled and wait for a scan, so the bound stays 9; run it again once they have reports'
  run grep -c '^expect_cmd: trivy-criticals --max 9$' "$SANDBOX/w.yaml"
  assert_output 1
}

@test "--ratchet never raises the bound: above it exits 1 and the bound stays" {
  manifest 1
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)" "$(vuln CVE-4 CRITICAL 3)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_failure 1
  assert_line --index -1 'ratchet: 2 is above the bound 1, which never goes up; bump images until the count is at or under it'
  run grep -c '^expect_cmd: trivy-criticals --max 1$' "$SANDBOX/w.yaml"
  assert_output 1
}

@test "--ratchet takes no --max, and a manifest with no trivy-criticals bound is a usage error" {
  manifest 9
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml" --max 3
  assert_failure 64
  printf 'name: w\nexpect_cmd: other --max 3\n' > "$SANDBOX/w.yaml"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_failure 64
  assert_output --partial 'has no'
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/missing.yaml"
  assert_failure 64
}

@test "--ratchet counts the cluster the manifest's expect_cmd names, and refuses another" {
  printf 'name: w\nexpect_cmd: trivy-criticals --context lab --max 9\n' > "$SANDBOX/w.yaml"
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --context home-k3s --ratchet "$SANDBOX/w.yaml"
  assert_failure 64
  assert_output --partial 'bounds lab, not home-k3s'
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_success
  assert_line --index -1 "ratchet: bound 9 -> 1 in $SANDBOX/w.yaml"
  run grep -c -- '--context lab .* get vulnerabilityreports -A -o json' "$SANDBOX/kubectl.log"
  assert_output 1
  run grep -c '^expect_cmd: trivy-criticals --context lab --max 1$' "$SANDBOX/w.yaml"
  assert_output 1
}

@test "--ratchet writes through a symlinked manifest, and two bound lines or an empty path are usage errors" {
  manifest 9
  ln -s "$SANDBOX/w.yaml" "$SANDBOX/link.yaml"
  reports "$(report app/a 1.0 "$(vuln CVE-1 CRITICAL 1.1)")"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/link.yaml"
  assert_success
  [ -L "$SANDBOX/link.yaml" ]
  run grep -c '^expect_cmd: trivy-criticals --max 1$' "$SANDBOX/w.yaml"
  assert_output 1
  printf 'expect_cmd: trivy-criticals --max 3\nexpect_cmd: trivy-criticals --max 4\n' > "$SANDBOX/w.yaml"
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet "$SANDBOX/w.yaml"
  assert_failure 64
  assert_output --partial 'has no single'
  run "$REPO_ROOT/.local/bin/trivy-criticals" --ratchet ''
  assert_failure 64
  assert_output --partial 'needs a value'
}
