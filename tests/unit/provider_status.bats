#!/usr/bin/env bats
# provider-status: only incidents on components we use trip the watch, and a status page
# that cannot be read is never read as all clear. The roster is the repo's
# .config/provider-status/providers.tsv, so these cases pin its filters too.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # curl answers each host from $SANDBOX/feeds/<host>.json; a missing file is a dead page
  mkdir -p "$SANDBOX/feeds"
  cat > "$SANDBOX/bin/curl" <<CURL
#!/usr/bin/env bash
url="\${*: -1}"; host="\${url#https://}"; host="\${host%%/*}"
cat "$SANDBOX/feeds/\$host.json" 2>/dev/null
CURL
  chmod +x "$SANDBOX/bin/curl"
  export PROVIDER_STATUS_ROSTER="$REPO_ROOT/.config/provider-status/providers.tsv"
  for h in www.githubstatus.com status.claude.com www.cloudflarestatus.com status.mistral.ai status.cerebras.ai status.sambanova.ai status.digitalocean.com; do feed "$h" '[]'; done
  aws '[]'
}

# feed <host> <incidents json array>
feed() { printf '{"incidents":%s}' "$2" > "$SANDBOX/feeds/$1.json"; }
inc() { printf '{"name":"%s","impact":"%s","components":[%s]}' "$1" "$2" "$3"; }
# cf <product>...: Cloudflare components from its "Sites and Services" group, comma-joined
# aws <events json array>: the AWS health feed, UTF-16 with a byte order mark as AWS serves it
aws() { printf '%s' "$1" | iconv -f UTF-8 -t UTF-16 > "$SANDBOX/feeds/health.aws.amazon.com.json"; }
# ev <region key> <status> <service key> [<impacted key>...]: one AWS event
ev() {
  local svc=$3 k imp=() IFS=,; for k in "${@:4}"; do imp+=("\"$k\":{\"service_name\":\"x\",\"current\":\"$2\"}"); done
  printf '{"region_name":"%s","status":"%s","service":"%s","service_name":"%s","summary":"Increased Error Rates","impacted_services":{%s}}' "$1" "$2" "$svc" "$svc" "${imp[*]}"
}
# do_c <region> <group id>: a DigitalOcean component, a region inside a product group
do_c() { printf '{"name":"%s","group_id":"%s"}' "$1" "$2"; }
cf() { local n out=(); for n in "$@"; do out+=("$(printf '{"name":"%s","group_id":"1km35smx8p41"}' "$n")"); done; local IFS=,; echo "${out[*]}"; }

@test "no incidents anywhere is all clear" {
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''
}

@test "incidents on components we do not use stay clear" {
  feed www.githubstatus.com "[$(inc 'Copilot down' critical '{"name":"Copilot"}')]"
  feed status.claude.com "[$(inc 'Gmail connector' minor '{"name":"claude.ai"},{"name":"Claude Code"}')]"
  feed www.cloudflarestatus.com "[$(inc 'R2 latency' minor '{"name":"R2"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''
}

@test "an incident on a component we use trips, named by provider" {
  feed www.githubstatus.com "[$(inc 'Actions delayed' minor '{"name":"Actions"}')]"
  feed status.claude.com "[$(inc 'Elevated errors' major '{"name":"Claude API (api.anthropic.com)"}')]"
  feed www.cloudflarestatus.com "[$(inc 'Network issues' major '')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'GitHub: Actions delayed (minor)'
  assert_line 'Claude: Elevated errors (major)'
  assert_line 'Cloudflare: Network issues (major)'
}

@test "a major Cloudflare incident trips only on a product the fleet uses or a region" {
  feed www.cloudflarestatus.com "[$(inc 'Magic Transit degraded' major "$(cf 'Magic Transit')")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  feed www.cloudflarestatus.com "[$(inc 'Spectrum down' critical "$(cf Spectrum 'Magic Transit')"),$(inc 'Elevated errors for R2 uploads' major "$(cf R2)"),$(inc 'Workers down' critical "$(cf Workers)")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  feed www.cloudflarestatus.com "[$(inc 'Magic Transit degraded' major "$(cf 'Magic Transit')"),$(inc 'Edge errors' major "$(cf 'Magic Transit' 'CDN/Cache')"),$(inc 'Workers AI down' critical "$(cf 'Workers AI')"),$(inc 'IAD degraded' major '{"name":"Ashburn, VA, United States - (IAD)","group_id":"4l01sk5cdn5c"}'),$(inc 'Tunnel flaps' minor "$(cf Tunnel)")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Cloudflare: Edge errors (major)'
  assert_line 'Cloudflare: Workers AI down (critical)'
  assert_line 'Cloudflare: IAD degraded (major)'
  assert_line 'Cloudflare: Tunnel flaps (minor)'
  refute_line --partial 'Magic Transit degraded'

  # a component with no group, or a region beside an unused product, still counts
  feed www.cloudflarestatus.com "[$(inc 'Ungrouped' major '{"name":"New thing"}'),$(inc 'R2 and IAD' major "$(cf R2),{\"name\":\"Ashburn, VA, United States - (IAD)\",\"group_id\":\"4l01sk5cdn5c\"}")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Cloudflare: Ungrouped (major)'
  assert_line 'Cloudflare: R2 and IAD (major)'
}

@test "a Cloudflare Dashboard-only incident stays clear, Dashboard plus API trips" {
  feed www.cloudflarestatus.com "[$(inc 'Email Delivery Delays' critical "$(cf Dashboard)")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  feed www.cloudflarestatus.com "[$(inc 'Dashboard and API issues' major "$(cf Dashboard API)")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Cloudflare: Dashboard and API issues (major)'
}

@test "an unreadable page is UNREACHABLE, never clear, and an incident outranks it" {
  rm "$SANDBOX/feeds/status.claude.com.json"
  echo 'not json' > "$SANDBOX/feeds/www.cloudflarestatus.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'UNREACHABLE Claude: status.claude.com'
  assert_line 'UNREACHABLE Cloudflare: www.cloudflarestatus.com'

  # the same rows in --json read unreachable, never ok, and keep the exit code
  run "$REPO_ROOT/.local/bin/provider-status" --json
  assert_failure 2
  [ "$(jq -r '.[] | select(.name == "Claude") | .state' <<<"$output")" = unreachable ]
  [ "$(jq -r '.[] | select(.name == "Cloudflare") | .state' <<<"$output")" = unreachable ]

  feed www.githubstatus.com "[$(inc 'Git down' critical '{"name":"Git Operations"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'GitHub: Git down (critical)'
}

@test "an unknown argument is refused, never read as a verdict" {
  run "$REPO_ROOT/.local/bin/provider-status" --quiet
  assert_failure 64
  assert_output --partial 'unknown argument: --quiet'
}

@test "a free LLM host trips on its API components and not on its console" {
  feed status.mistral.ai "[$(inc 'Console slow' minor '{"name":"Console"}')]"
  feed status.cerebras.ai "[$(inc 'Console down' major '{"name":"Developer Console"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  feed status.mistral.ai "[$(inc 'Completions failing' major '{"name":"Completion API"}')]"
  feed status.sambanova.ai "[$(inc 'Gateway errors' minor '{"name":"SambaCloud API Gateway"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Mistral: Completions failing (major)'
  assert_line 'SambaNova: Gateway errors (minor)'
}

@test "--json lists every roster row with a state, an incident row with its incidents" {
  run "$REPO_ROOT/.local/bin/provider-status" --json
  assert_success
  [ "$(jq -r 'map(.name) | join(",")' <<<"$output")" = GitHub,Claude,Cloudflare,Mistral,Cerebras,SambaNova,DigitalOcean,AWS ]
  [ "$(jq -r 'map(.state) | unique | join(",")' <<<"$output")" = ok ]

  feed www.githubstatus.com "[$(inc 'Actions delayed' major '{"name":"Actions"},{"name":"Webhooks"}')]"
  run "$REPO_ROOT/.local/bin/provider-status" --json
  assert_failure 1
  jq -e '.[] | select(.name == "GitHub") | .state == "incident" and .kind == "statuspage"
    and .page == "https://www.githubstatus.com" and .incidents == [{"name":"Actions delayed","impact":"major","url":null,"components":["Actions","Webhooks"]}]' <<<"$output"
  jq -e '.[] | select(.name == "Claude") | .state == "ok" and .incidents == []' <<<"$output"
}

@test "names read only their own rows, and a name no row has reads unreachable, never clear" {
  feed www.githubstatus.com "[$(inc 'Actions delayed' major '{"name":"Actions"}')]"
  rm "$SANDBOX/feeds/status.claude.com.json"
  # agent-land's outage read: GitHub alone, so a dead page elsewhere does not change its answer
  run "$REPO_ROOT/.local/bin/provider-status" --json GitHub
  assert_failure 1
  jq -e 'length == 1 and .[0].name == "GitHub" and .[0].incidents[0].components == ["Actions"]' <<<"$output"
  run --separate-stderr "$REPO_ROOT/.local/bin/provider-status" --json GitHubX
  assert_failure 2
  jq -e 'length == 1 and .[0].name == "roster" and .[0].state == "unreachable"' <<<"$output"
}

@test "DigitalOcean trips on a product we use in Global or NYC3, not elsewhere" {
  feed status.digitalocean.com "[$(inc 'SFO2 droplets' major "$(do_c SFO2 4rgs7bbljl8d)"),$(inc 'Functions down' critical "$(do_c Global q6r6dg0ss2js)"),$(inc 'Billing slow' minor '{"name":"Billing","group_id":null}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  feed status.digitalocean.com "[$(inc 'DOKS node connectivity' minor "$(do_c Global gb3gs5vj7js2)"),$(inc 'NYC3 databases' major "$(do_c NYC1 kl8qv98c9brp),$(do_c NYC3 kl8qv98c9brp)"),$(inc 'API errors' minor '{"name":"API","group_id":null}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'DigitalOcean: DOKS node connectivity (minor)'
  assert_line 'DigitalOcean: NYC3 databases (major)'
  assert_line 'DigitalOcean: API errors (minor)'

  # a product group the roster does not know counts, so a changed group id never hides one
  feed status.digitalocean.com "[$(inc 'New product down' major "$(do_c NYC3 zzzznewgroup)")]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'DigitalOcean: New product down (major)'
}

@test "AWS trips on a us-east-2 service the runners use or a region-wide event, not another region" {
  aws "[$(ev UAE 3 multipleservices-me-central-1 ec2-me-central-1 s3-me-central-1),$(ev Ohio 2 lambda-us-east-2),$(ev Ohio 0 ec2-us-east-2)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  aws "[$(ev Ohio 2 multipleservices-us-east-2 lambda-us-east-2 ec2-us-east-2),$(ev Ohio 1 ec2systemsmanager-us-east-2)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'AWS: Ohio multipleservices-us-east-2: Increased Error Rates (major)'
  assert_line 'AWS: Ohio ec2systemsmanager-us-east-2: Increased Error Rates (minor)'

  # an impacted service counts even under an event filed on another service
  aws "[$(ev Ohio 3 lambda-us-east-2 s3-us-east-2)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'AWS: Ohio lambda-us-east-2: Increased Error Rates (critical)'

  # an empty feed served as plain UTF-8 is clear; one that is not JSON is unreachable
  printf '[]' > "$SANDBOX/feeds/health.aws.amazon.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  printf '\xef\xbb\xbf[%s]' "$(ev Ohio 3 ec2-us-east-2)" > "$SANDBOX/feeds/health.aws.amazon.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'AWS: Ohio ec2-us-east-2: Increased Error Rates (critical)'
  printf '<html>' | iconv -f UTF-8 -t UTF-16 > "$SANDBOX/feeds/health.aws.amazon.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'UNREACHABLE AWS: health.aws.amazon.com'
}

@test "a missing, empty or malformed roster or an unknown kind is unreachable, never clear" {
  PROVIDER_STATUS_ROSTER="$SANDBOX/none.tsv" run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line "UNREACHABLE roster: $SANDBOX/none.tsv"
  PROVIDER_STATUS_ROSTER="$SANDBOX/none.tsv" run --separate-stderr "$REPO_ROOT/.local/bin/provider-status" --json
  assert_failure 2
  jq -e 'length == 1 and .[0].name == "roster" and .[0].state == "unreachable"' <<<"$output"

  # a roster cut down to its comments is no roster
  printf '# comment\n\n' > "$SANDBOX/roster.tsv"
  PROVIDER_STATUS_ROSTER="$SANDBOX/roster.tsv" run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line "UNREACHABLE roster: $SANDBOX/roster.tsv"

  printf '# comment\n\nGitHub\tstatuspage\thttps://www.githubstatus.com/x\ttrue\nOdd\trss\thttps://www.githubstatus.com/y\ttrue\nTwo\t\tstatuspage\thttps://www.githubstatus.com/z\n' > "$SANDBOX/roster.tsv"
  PROVIDER_STATUS_ROSTER="$SANDBOX/roster.tsv" run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'UNREACHABLE Odd: www.githubstatus.com'
  assert_line --partial 'unknown kind: rss'
  assert_line "provider-status: $SANDBOX/roster.tsv:5: not four tab-separated fields"
  assert_line --partial 'UNREACHABLE Two:'
  refute_line --partial 'UNREACHABLE GitHub'
}
