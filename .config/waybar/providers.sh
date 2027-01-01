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
# One jq pass: hub's level, its count of providers not ok, when it read, then its lines.
out="$(jq -er 'if (.level | type) == "string" and (.says | type) == "array"
  then .level, (.open // 0), (.at // 0), .says[] else error end' <<< "$raw" 2>/dev/null)" ||
  waybar_unknown "$ICON" "$title" "hub providers: not its answer"
mapfile -t ans <<< "$out"
level="${ans[0]}" open="${ans[1]}" at="${ans[2]}"

[ "$level" = ok ] && { emit "" "" ok; exit 0; }
case "$level" in bad) lv=2 ;; *) lv=1 ;; esac
# None open means the answer itself was not read (its `says` names why).
((open > 0)) || open='?'

tip="$title"
for line in "${ans[@]:3}"; do
  tip+=$'\n'"$(pango_esc "$line")"
done
((at > 0)) && tip+=$'\n\n'"$(paint "$C_DIM" "read $(date -d "@$at" +%H:%M); click for Infra's Providers")"

emit "$(paint "${LEVEL_COLOUR[$lv]}" "$ICON $open")" "$tip" "${LEVEL_CLASS[$lv]}"
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
