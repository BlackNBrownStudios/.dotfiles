#!/usr/bin/env bats
# provider-status: only incidents on components we use trip the watch, and a status page
# that cannot be read is never read as all clear.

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
  for h in www.githubstatus.com status.claude.com www.cloudflarestatus.com status.mistral.ai status.cerebras.ai status.sambanova.ai; do feed "$h" '[]'; done
}

# feed <host> <incidents json array>
feed() { printf '{"incidents":%s}' "$2" > "$SANDBOX/feeds/$1.json"; }
inc() { printf '{"name":"%s","impact":"%s","components":[%s]}' "$1" "$2" "$3"; }
# cf <product>...: Cloudflare components from its "Sites and Services" group, comma-joined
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
