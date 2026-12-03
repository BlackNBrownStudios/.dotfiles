# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# capabilities.sh - the one reader of capabilities.md's human-only keys, sourced by agent-ask (its post
# check on an action ask) and fleet-dispatch (a needs-person skip reaches the human only with a key).

# capability_keys <doc> -> the keys of the human-only table in <doc> (the `## The human's` section, first
# cell of each row), one a line; nothing when the doc cannot be read.
capability_keys() {
  awk -F'|' '/^## / { on = ($0 ~ /^## The human/); next }
    on && $2 ~ /^ *`[a-z0-9-]+` *$/ { k = $2; gsub(/[ `]/, "", k); print k }' "$1" 2>/dev/null
}
