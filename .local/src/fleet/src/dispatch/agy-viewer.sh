#!/bin/sh
# The replay must refuse a missing login before the TUI opens its sign-in prompt.
timeout "$1" agy login --status >/dev/null
rc=$?
if [ "$rc" -ne 0 ]; then
  printf 'agy viewer: login status failed (rc %s); sign in with agy login\n' "$rc" >&2
  exit "$rc"
fi
exec agy --settings "$(jq -nc --arg d "$PWD" '{trustedWorkspaces: [$d]}')" $(jq -rR 'fromjson? | select(.event == "init") | "--conversation " + .conversation_id' "$2" 2>/dev/null | head -n 1)
