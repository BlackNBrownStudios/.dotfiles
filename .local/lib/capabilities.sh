# shellcheck shell=bash
# capabilities.md, read by more than one tool: agent-ask (`capability-keys` and the post check, judge.sh) and fleet-dispatch (the person
# a human-rule skip names, judge_ask).

# capability_keys <doc>: the keys of the human-only table in <doc> (its `## The human's` section, first
# cell of each row), one per line; nothing when <doc> cannot be read (awk given no file reads stdin).
capability_keys() {
  [ -r "$1" ] || return 0
  awk -F'|' '/^## / { on = ($0 ~ /^## The human/); next }
    on && $2 ~ /^ *`[a-z0-9-]+` *$/ { k = $2; gsub(/[ `]/, "", k); print k }' "$1"
}
