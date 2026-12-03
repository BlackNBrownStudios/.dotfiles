#!/usr/bin/env bash
# Waybar module: the providers chip (custom/providers), shown only while a third-party service we
# depend on (GitHub, Claude, Cloudflare, AWS, ...) names an open incident or cannot be read.
# Bar: the icon and the count of providers not ok, red when an incident is major or critical,
# else amber. The hover: hub-core's lines, one per incident (`GitHub: Actions down (critical)`)
# or per feed not read. All clear prints no text, so the chip hides.
#
# It computes nothing: `hub providers --json` is hub_core::providers, the read Infra's Providers
# section shows on the hub and agent-web, with its `level` and `says`. hub unreadable, or an
# answer that is not one, reads ? in amber, never a hidden chip (dashboards.md rule 6).

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"

# nf-fa-cloud, written as an escape so an editor cannot strip it.
ICON=$'\uf0c2'
title="<b>Providers</b>"
# Longer than pango.sh's HUB_TIMEOUT: a cold read runs provider-status, which reads each feed in
# turn (curl -m 10 --retry 1), so one dead feed takes about 20s; killed first, no answer is ever
# kept and the chip would read ? on every tick. Under the module's 60s interval.
PROVIDERS_TIMEOUT=45

err="$(mktemp)"; trap 'rm -f "$err"' EXIT
raw="$(timeout "$PROVIDERS_TIMEOUT" "$HUB" providers --json 2>"$err")" || waybar_unknown "$ICON" "$title" "hub providers failed: $(head -c 200 "$err")"
jq -e '(.level | type) == "string" and (.says | type) == "array"' <<< "$raw" > /dev/null 2>&1 || waybar_unknown "$ICON" "$title" "hub providers: not its answer"

level="$(jq -r '.level' <<< "$raw")"
[ "$level" = ok ] && { emit "" "" ok; exit 0; }
case "$level" in bad) lv=2 ;; *) lv=1 ;; esac
# The providers not ok; none means the answer itself was not read (its `says` names why).
open="$(jq -r '[.rows[]? | select(.state != "ok")] | length' <<< "$raw")"
((open > 0)) || open='?'

tip="$title"
while IFS= read -r line; do
  tip+=$'\n'"$(pango_esc "$line")"
done < <(jq -r '.says[]' <<< "$raw")
at="$(jq -r '.at // 0' <<< "$raw")"
((at > 0)) && tip+=$'\n\n'"$(paint "$C_DIM" "read $(date -d "@$at" +%H:%M); click for Infra's Providers")"

emit "$(paint "${LEVEL_COLOUR[$lv]}" "$ICON $open")" "$tip" "${LEVEL_CLASS[$lv]}"
