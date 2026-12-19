# shellcheck shell=bash
# capabilities.md's human-only table for bash: fleet-dispatch reads it (the person a human-rule skip names, judge_ask).
# agent-ask (`capability-keys` and the post check) reads the same table through the Rust twin, agent_core::capabilities.

# capability_acts <doc>: each row of the human-only table in <doc> (its `## The human's` section) as `<key>: <action>`,
# one per line; nothing when <doc> cannot be read (awk given no file reads stdin). The dispatch judge reads these
# lines, so a key means the act its row names and not whatever its name suggests (a SOPS secret is not
# `store-credential`; ar-7495).
capability_acts() {
  [ -r "$1" ] || return 0
  awk -F'|' '/^## / { on = ($0 ~ /^## The human/); next }
    on && $2 ~ /^ *`[a-z0-9-]+` *$/ { k = $2; gsub(/[ `]/, "", k); a = $3; gsub(/^ +| +$/, "", a); print k ": " a }' "$1"
}

# capability_keys <doc>: the keys of that table, one per line.
capability_keys() { capability_acts "$1" | cut -d: -f1; }
