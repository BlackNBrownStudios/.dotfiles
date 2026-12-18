#!/usr/bin/env bash
# lane-to-owner.sh [--queue <dir>] [--verdicts <file>] -- the one data pass of ar-7683 P7: a board row's
# `lane` became its `owner`, so the records that kept it take the new key.
#   - each queue item's head (the lines before its first `---`): `lane: agent|human` becomes `owner: ...`;
#     a free-text `owner:` already there becomes `owner_note:` first, and a free-text `lane:` becomes
#     `lane_note:`, so no reader takes prose for an owner. The item keeps its mtime (`mine --newest` reads it).
#   - each fleet-dispatch verdict line: its `lane` key becomes `owner`, in place in the object.
# Idempotent: a second run changes nothing. The queue rewrite holds the queue lock (.lock, as agent-queue
# writers take it). The verdicts file has no lock of its own (every writer appends), so the rewrite reads
# to its last whole line, converts, and re-reads any lines appended meanwhile before the swap.
set -euo pipefail

# shellcheck source=../../../lib/agent-store.sh
. "$(dirname "$(readlink -f "$0")")/../../../lib/agent-store.sh"   # store_dir: each store by its registry name
queue="${AGENT_QUEUE_DIR:-$(store_dir queue)}"
verdicts="${FLEET_DISPATCH_DIR:-$(store_dir dispatch)}/verdicts.jsonl"
while [ $# -gt 0 ]; do
  case "$1" in
    --queue) queue="${2:?--queue needs a dir}"; shift 2 ;;
    --verdicts) verdicts="${2:?--verdicts needs a file}"; shift 2 ;;
    *) echo "usage: lane-to-owner.sh [--queue <dir>] [--verdicts <file>]" >&2; exit 2 ;;
  esac
done

# The head rewrite, one item at a time on stdin -> stdout.
HEAD_AWK='
  !done && $0 == "---" { done = 1 }
  !done && /^owner: / { v = substr($0, 8); if (v != "agent" && v != "human") $0 = "owner_note: " v }
  !done && /^lane: / { v = substr($0, 7); $0 = ((v == "agent" || v == "human") ? "owner: " : "lane_note: ") v }
  { print }'

items=0
if [ -d "$queue" ]; then
  exec 8>"$queue/.lock"
  flock -w 60 8 || { echo "lane-to-owner: the queue lock stayed busy 60 s; nothing changed, run it again" >&2; exit 1; }
  while IFS= read -r -d '' f; do
    tmp="$f.owner.$$"
    awk "$HEAD_AWK" "$f" >"$tmp"
    if cmp -s "$f" "$tmp"; then rm -f "$tmp"; continue; fi
    touch -r "$f" "$tmp"
    mv "$tmp" "$f"
    items=$((items + 1))
  done < <(grep -rlZ --include='*.md' -E '^(lane|owner): ' "$queue" 2>/dev/null || true)
  exec 8>&-
fi

# shellcheck disable=SC2016 # jq source, not shell
VERDICT_JQ='. as $l | (fromjson? // null) as $o
  | if ($o | type) == "object" and ($o | has("lane")) and ($o | has("owner") | not)
    then $o | with_entries(if .key == "lane" then .key = "owner" else . end) | tojson
    else $l end'

# whole_upto <file> <bytes> -> the byte count of its lines that end within the first <bytes>, so a read
# never cuts a line a writer is still appending.
whole_upto() { head -c "$2" "$1" | perl -e 'local $/; my $s = <STDIN> // ""; print rindex($s, "\n") + 1'; }

lines=0
if [ -f "$verdicts" ]; then
  tmp="$verdicts.owner.$$"
  n=$(whole_upto "$verdicts" "$(stat -c %s "$verdicts")")
  head -c "$n" "$verdicts" | jq -rR "$VERDICT_JQ" >"$tmp"
  # Lines appended during the pass, converted the same way, until no whole line is left unread.
  while m=$(whole_upto "$verdicts" "$(stat -c %s "$verdicts")"); [ "$m" -gt "$n" ]; do
    dd if="$verdicts" iflag=skip_bytes,count_bytes skip="$n" count="$((m - n))" status=none | jq -rR "$VERDICT_JQ" >>"$tmp"
    n=$m
  done
  tail -c +"$((n + 1))" "$verdicts" >>"$tmp"   # a torn last line stays as it was
  if cmp -s "$verdicts" "$tmp"; then rm -f "$tmp"
  else
    lines=$(diff "$verdicts" "$tmp" | grep -c '^>' || true)
    mv "$tmp" "$verdicts"
  fi
fi

echo "lane-to-owner: $items queue items, $lines verdict lines rewritten"
