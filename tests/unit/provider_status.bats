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
  # curl answers each host from $SANDBOX/feeds/<host>.json with the status in <host>.code (200 if
  # none); a missing body is no answer (exit 7). It honors -f (exit 22 on a status of 400 or more,
  # no body), -o and -w (it prints the status: readers ask only for %{http_code}), so a reader that drops an error body fails here as live.
  mkdir -p "$SANDBOX/feeds"
  cat > "$SANDBOX/bin/curl" <<CURL
#!/usr/bin/env bash
url="\${*: -1}"; host="\${url#https://}"; host="\${host%%/*}"
out="" w="" f=0
while [ \$# -gt 1 ]; do
  case "\$1" in -o) out="\$2"; shift ;; -w) w="\$2"; shift ;; --*) ;; -*f*) f=1 ;; esac
  shift
done
body="$SANDBOX/feeds/\$host.json"
[ -f "\$body" ] || { [ -n "\$w" ] && printf 000; exit 7; }
code="\$(cat "$SANDBOX/feeds/\$host.code" 2>/dev/null || echo 200)"
[ "\$f" = 1 ] && [ "\$code" -ge 400 ] && exit 22
if [ -n "\$out" ]; then cat "\$body" > "\$out"; else cat "\$body"; fi
[ -z "\$w" ] || printf '%s' "\$code"
CURL
  chmod +x "$SANDBOX/bin/curl"
  export PROVIDER_STATUS_ROSTER="$REPO_ROOT/.config/provider-status/providers.tsv"
  for h in www.githubstatus.com status.claude.com www.cloudflarestatus.com status.mistral.ai status.cerebras.ai status.sambanova.ai status.digitalocean.com; do feed "$h" '[]'; done
  aws '[]'
  hz '[]'
  ts '[]'
  # fleet-forge hosts: the Forgejo host names, from the private runner conf on a real machine
  printf '#!/usr/bin/env bash\n[ "$1" = hosts ] && printf "%%s" "${FORGE_HOSTS-forge.test}"\n' > "$SANDBOX/bin/fleet-forge"
  chmod +x "$SANDBOX/bin/fleet-forge"
  fj forge.test pass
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
# hz <incidents json array> [<information list>]: the Hetzner status page, its Next.js data holding
# a cut of its systems tree and these incidents
hz() {
  local sys='[{"@id":"/systems/2","titleEn":"Cloud","parent":null},{"@id":"/systems/3","titleEn":"Cloud Server","parent":"/systems/2"},{"@id":"/systems/91","titleEn":"Object Storage","parent":"/systems/2"},{"@id":"/systems/13","titleEn":"Locations","parent":null},{"@id":"/systems/17","titleEn":"HEL1","parent":"/systems/13"},{"@id":"/systems/73","titleEn":"HEL1-DC2","parent":"/systems/17"},{"@id":"/systems/14","titleEn":"FSN1","parent":"/systems/13"},{"@id":"/systems/64","titleEn":"FSN1-DC8","parent":"/systems/14"},{"@id":"/systems/44","titleEn":"vSwitch","parent":null}]'
  printf '<html><head><title>Hetzner Online Status</title></head><body><div id="__next"></div><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"systems":%s,"incidents":{"topNotification":%s,"informationList":%s,"maintenanceList":[]}}}}</script></body></html>\n' \
    "$sys" "$1" "${2:-[]}" > "$SANDBOX/feeds/status.hetzner.com.json"
}
# hi <id> <title> <state> <type> <system id>: one Hetzner incident
hi() { printf '{"id":%s,"uuid":"u%s","titleEn":"%s","incidentState":"%s","incidentType":"%s","system":"/systems/%s"}' "$1" "$@"; }
# ts <incidents json array>: Tailscale's incident.io summary; ti <name> <impact> <components>: one incident
ts() { printf '{"ongoing_incidents":%s,"in_progress_maintenances":[]}' "$1" > "$SANDBOX/feeds/status.tailscale.com.json"; }
ti() { printf '{"name":"%s","current_worst_impact":"%s","url":"https://status.tailscale.com/incidents/1","affected_components":[%s]}' "$@"; }
# fj <host> <status> [<http code>]: Forgejo's /api/healthz answer on that host (fail is HTTP 424)
fj() {
  printf '{"status":"%s","description":"Forgejo Git Server"}' "$2" > "$SANDBOX/feeds/$1.json"
  printf '%s' "${3:-200}" > "$SANDBOX/feeds/$1.code"
}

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
  # Cloudflare answered in a format we cannot read, so it trips for repair, dead Claude or not
  assert_line 'reason: status feed or roster row to repair: Cloudflare'
  assert_line 'page: normal'
  refute_line --partial 'unreadable:'

  # the same rows in --json read unreachable, never ok, and keep the exit code
  run "$REPO_ROOT/.local/bin/provider-status" --json
  assert_failure 2
  [ "$(jq -r '.[] | select(.name == "Claude") | .state' <<<"$output")" = unreachable ]
  [ "$(jq -r '.[] | select(.name == "Cloudflare") | .state' <<<"$output")" = unreachable ]

  feed www.githubstatus.com "[$(inc 'Git down' critical '{"name":"Git Operations"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'GitHub: Git down (critical)'
  # the line would hide the incident's trip
  refute_line --partial 'unreadable:'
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
  [ "$(jq -r 'map(.name) | join(",")' <<<"$output")" = GitHub,Claude,Cloudflare,Mistral,Cerebras,SambaNova,DigitalOcean,AWS,Hetzner,Forgejo,Tailscale ]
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

@test "a feed that does not answer holds the watch, one that moved or changed trips it for repair" {
  # Sentinel reads unreadable: as UNKNOWN; without it a dead page paged as an incident (ar-11574)
  local page="$SANDBOX/feeds/status.sambanova.ai" code
  for code in 403 429 500 503; do
    echo "$code" > "$page.code"
    run "$REPO_ROOT/.local/bin/provider-status"
    assert_failure 2
    assert_line 'unreadable: status of SambaNova'
    refute_line --partial 'page:'
    refute_line --partial 'reason:'
  done
  for code in 301 404 410; do
    echo "$code" > "$page.code"
    run "$REPO_ROOT/.local/bin/provider-status"
    assert_failure 2
    assert_line 'reason: status feed or roster row to repair: SambaNova'
    assert_line 'page: normal'
    refute_line --partial 'unreadable:'
  done
  rm "$page.code" "$page.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'unreadable: status of SambaNova'
}

@test "a missing, empty or malformed roster or an unknown kind is unreachable, never clear" {
  PROVIDER_STATUS_ROSTER="$SANDBOX/none.tsv" run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line "UNREACHABLE roster: $SANDBOX/none.tsv"
  assert_line 'reason: status feed or roster row to repair: roster'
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
  assert_line 'reason: status feed or roster row to repair: Odd,Two'
  refute_line --partial 'UNREACHABLE GitHub'
}

@test "the page line ranks a trip: urgent for a major outage, high for a partial one, normal for less, none for a dead page" {
  # a degradation (minor) or an incident with no impact pages normal, as before this level existed
  feed www.githubstatus.com "[$(inc 'Actions delayed' minor '{"name":"Actions"}'),$(inc 'Webhooks note' none '{"name":"Webhooks"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'page: normal'

  # a partial outage (Statuspage's major) pages high, a major outage (critical) urgent
  feed status.claude.com "[$(inc 'API errors' major '{"name":"Claude API (api.anthropic.com)"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'page: high'
  feed status.claude.com "[$(inc 'API down' critical '{"name":"Claude API (api.anthropic.com)"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'page: urgent'
  assert_equal "$(grep -c '^page:' <<<"$output")" 1

  feed www.githubstatus.com '[]'; feed status.claude.com '[]'
  rm "$SANDBOX/feeds/www.cloudflarestatus.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'unreadable: status of Cloudflare'
  refute_line --partial 'page:'

  # operational everywhere pages nothing, and --json never carries the line
  feed www.cloudflarestatus.com '[]'
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''
  feed status.claude.com "[$(inc 'API down' critical '{"name":"Claude API (api.anthropic.com)"}')]"
  run "$REPO_ROOT/.local/bin/provider-status" --json
  assert_failure 1
  jq -e 'type == "array"' <<<"$output"
}

@test "Hetzner trips on an open outage on our Cloud server or HEL1, not a notice elsewhere or a maintenance" {
  hz "[$(hi 1 'Fault of vSwitch coupling' in_progress outage 44),$(hi 2 'UPS tests in HEL1-DC2' in_progress maintenance 73),$(hi 3 'Power outage FSN1-DC8' in_progress outage 64),$(hi 4 'Cloud Server API errors' resolved outage 3),$(hi 5 'Cloud Server reboots' planned outage 3)]" \
    "[$(hi 6 'Object Storage HEL: new buckets unavailable' in_progress other 91),$(hi 9 'Image archive migration' update other 3),$(hi 10 'Firmware advisory' identified other 73)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success
  assert_output ''

  # a datacenter names its location too, and one incident in two lists is one line
  hz "[$(hi 7 'Network outage in HEL1-DC2' identified outage 73),$(hi 8 'Cloud Server degraded' in_progress other 3)]" "[$(hi 7 'Network outage in HEL1-DC2' identified outage 73)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Hetzner: Network outage in HEL1-DC2 (major)'
  assert_line 'Hetzner: Cloud Server degraded (minor)'
  assert_equal "$(grep -c 'Network outage' <<<"$output")" 1
  assert_line 'page: high'
  run "$REPO_ROOT/.local/bin/provider-status" --json Hetzner
  jq -e '.[0].incidents[0] | .url == "https://status.hetzner.com/incident/u7" and .components == ["HEL1-DC2","HEL1","Locations"]' <<<"$output"

  # an outage naming no system, or one the page's tree does not hold, may be ours: it counts
  hz "[$(hi 11 'Unknown system fault' in_progress outage 999)]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Hetzner: Unknown system fault (major)'
  hz '[{"id":12,"uuid":"u12","titleEn":"Platform-wide outage","incidentState":"in_progress","incidentType":"outage","system":null}]'
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Hetzner: Platform-wide outage (major)'

  # a page that no longer embeds its data is unreachable, never clear
  printf '<html><body>maintenance</body></html>\n' > "$SANDBOX/feeds/status.hetzner.com.json"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'UNREACHABLE Hetzner: status.hetzner.com'

  # an outage filed on a whole parent (Cloud, a location tree) covers our server too, but one on a
  # sibling product (Object Storage, whose chain also holds Cloud) does not
  hz "[$(hi 30 'Cloud API down' in_progress outage 2)]"
  run "$REPO_ROOT/.local/bin/provider-status" Hetzner
  assert_failure 1
  assert_line 'Hetzner: Cloud API down (major)'
  hz "[$(hi 31 'Buckets slow' in_progress outage 91)]"
  run "$REPO_ROOT/.local/bin/provider-status" Hetzner
  assert_success
  hz "[$(hi 32 'All locations' in_progress outage 13)]"
  run "$REPO_ROOT/.local/bin/provider-status" Hetzner
  assert_failure 1
  assert_line 'Hetzner: All locations (major)'
}

@test "Forgejo is our own: warn is minor, fail or a 5xx critical, no answer from every host major, and no host listed unreachable" {
  fj forge.test warn
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: forge.test health: warn (minor)'
  assert_line 'page: normal'

  # Forgejo answers fail with HTTP 424: the body is still read
  fj forge.test fail 424
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: forge.test health: fail (critical)'
  assert_line 'page: urgent'

  # a proxy's 5xx in front of a dead Forgejo is an answered failure
  printf '<html>Bad Gateway</html>' > "$SANDBOX/feeds/forge.test.json"; printf 502 > "$SANDBOX/feeds/forge.test.code"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: forge.test health: HTTP 502 (critical)'
  assert_line 'page: urgent'

  # no host listed is unreachable
  FORGE_HOSTS='' run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 2
  assert_line 'UNREACHABLE Forgejo: fleet-forge hosts'
}

@test "a Forgejo answer with no health status (2xx, 3xx, 4xx) is unreadable, never an outage" {
  printf '<html>Sign in</html>' > "$SANDBOX/feeds/forge.test.json"
  for code in 200 302 403 404 429; do
    printf '%s' "$code" > "$SANDBOX/feeds/forge.test.code"
    run "$REPO_ROOT/.local/bin/provider-status"
    assert_failure 2
    assert_line 'UNREACHABLE Forgejo: forge.test'
    assert_line 'unreadable: status of Forgejo'
    refute_line --partial 'Forgejo: forge.test health'
  done
  # a status string that is not the health+json fail, on a 4xx, is no outage either
  for code in 403 404 429; do
    fj forge.test error "$code"
    run "$REPO_ROOT/.local/bin/provider-status"
    assert_failure 2
    assert_line 'UNREACHABLE Forgejo: forge.test'
    refute_line 'page: urgent'
  done
  # an open incident on another host still outranks the unreadable one
  fj alt.test fail 424
  FORGE_HOSTS='forge.test alt.test' run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: alt.test health: fail (critical)'
  assert_line 'page: urgent'
}

@test "a Forgejo pass alias (ok, up) is clear, and a 5xx with another status string is critical" {
  for st in pass ok up; do
    fj forge.test "$st"
    run "$REPO_ROOT/.local/bin/provider-status"
    assert_success
    assert_output ''
  done
  fj forge.test down 503
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: forge.test health: HTTP 503 down (critical)'
  assert_line 'page: urgent'
}

@test "a Forgejo host that does not answer is major when no host answers, minor while another does" {
  # another name answers pass: the silent one may be only this machine's path (a tailnet-only name
  # off the tailnet), but users of that name are cut off too, so it pages normal
  FORGE_HOSTS='forge.test alt.test' run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: alt.test health: no answer, another name answers (minor)'
  assert_line 'page: normal'
  refute_line --partial 'forge.test health'

  # no host answers: Forgejo is down, never unreachable
  rm "$SANDBOX/feeds/forge.test.json"
  FORGE_HOSTS='forge.test alt.test' run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Forgejo: forge.test health: no answer (major)'
  assert_line 'Forgejo: alt.test health: no answer (major)'
  assert_line 'page: high'
  refute_line --partial 'UNREACHABLE'
  FORGE_HOSTS='forge.test alt.test' run "$REPO_ROOT/.local/bin/provider-status" --json Forgejo
  jq -e '.[0].page == "https://forge.test" and (.[0].incidents | map(.url) | sort) == ["https://alt.test/api/healthz","https://forge.test/api/healthz"]' <<<"$output"
}

@test "Tailscale trips on its coordination service or relays, or an incident naming nothing" {
  ts "[$(ti 'Funnel slow' degraded_performance '{"name":"Funnel"}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_success

  ts "[$(ti 'Coordination errors' partial_outage '{"name":"Coordination service","group_name":null}')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Tailscale: Coordination errors (major)'
  assert_line 'page: high'

  ts "[$(ti 'Tailnets unreachable' full_outage '')]"
  run "$REPO_ROOT/.local/bin/provider-status"
  assert_failure 1
  assert_line 'Tailscale: Tailnets unreachable (critical)'
  assert_line 'page: urgent'
}
