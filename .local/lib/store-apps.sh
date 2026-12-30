# shellcheck shell=bash
# store-apps.sh - the store apps of every product, from project-map.json.
#
#   . store-apps.sh
#   store_apps    one {project, store, app} per line, each app once per product
#
# Each product's store targets (`trackers.<p>.targets[].live`: steam.app, play.package,
# testflight.app), the list release-state probes. store-reviews and store-sales read their
# stores for exactly these apps. A product not visible on this machine's profile is left out.

store_apps() {
  local map
  map="$(agent-core project map-file)"
  [ -f "$map" ] || { echo "no registry at $map" >&2; return 1; }
  jq -c --slurpfile keys <(agent-core project keys | jq -R .) '
    [(.trackers // {}) | to_entries[]
     | select(.value | type == "object") | .key as $p | select($keys | index($p))
     | (.value.targets // [])[] | objects | .live // {}
     | ({project: $p, store: "steam", app: .steam.app},
        {project: $p, store: "play", app: .play.package},
        {project: $p, store: "app_store", app: .testflight.app})
     | select(.app != null) | .app |= tostring] | unique[]' "$map"
}
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
