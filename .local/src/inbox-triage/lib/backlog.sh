#!/usr/bin/env bash
# agentctl-inbox-triage lib: what the --priority, --link and intake passes share: pt, the answer caches, managed_board, lane_batches.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# pt <project> <lane> <ptask args...>: one ptask write on a lane, or its echo under --dry-run.
pt() {
  local p="$1" lane="$2"; shift 2
  local -a on=()
  [ "$lane" = agent ] && on=(--owner agent)
  if [ "$DRY" = 1 ]; then printf 'would run: notes ptask'; printf ' %q' "$p" "${on[@]}" "$@"; echo; return 0; fi
  notes ptask "$p" "${on[@]}" "$@" >/dev/null || { say "$p ($lane): refused: $*"; proof_why "$p ($lane): ptask refused an edit"; FAILED=$((FAILED + 1)); return 1; }
}

# JQ_RC: a batch function's return when a jq of its own did not read; priority_batch's asked-again retry keeps
# it (any other return reads as 0 there), and lane_batches counts it as a failed batch.
# shellcheck disable=SC2034 # read by priority.sh
JQ_RC=77

# jq_into <array> <lines|nul> <jq args...>: the jq's output (stdin through it) into the caller's array
# <array>, a line an element (or a NUL-ended record with nul); fails when jq does. A mapfile over
# `< <(jq ...)` drops jq's exit, so a jq that did not start read as no rows and the pass as done
# (ar-8507, as ar-8323 for the loops).
jq_into() {
  local -n _into="$1"
  local mode="$2" f
  shift 2
  f="$(jq_feed "$@")" || return 1
  if [ "$mode" = nul ]; then mapfile -d '' -t _into <"$f"; else mapfile -t _into <"$f"; fi
  rm -f -- "$f"
}

# answer_feed <jq program>: the model's answer block (OUT, between its markers) through the program with jq -rR,
# into a new temp file whose path it prints; fails when jq does. The caller removes the file.
answer_feed() { sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$OUT" | sed '1d;$d' | jq_feed -rR "$1"; }

# triage_cache <kind> <project>: the one path of a dry run's kept answers, `<kind>-<project>.jsonl` in
# the state dir: link_cache and intake_cache (lib/intake.sh) are its kinds.
triage_cache() { printf '%s/inbox-triage/%s-%s.jsonl' "$INBOX_STATE" "$1" "$2"; }

# answers_kept <cache> <project>: the cached --dry-run answers (one JSON object a line) whose row,
# by owner and raw, is still among the rows on stdin (a JSON array; those of <project> count), one
# a line. A line cut short (a run killed mid-write) is dropped alone, never the whole cache. A dry
# run rewrites the cache to those, and appends its new answers after. The rows go in on stdin and
# the answers as a file: either can pass the 128 KB an argument holds.
answers_kept() {
  local cache="$1" p="$2" kept=''
  mkdir -p "$(dirname "$cache")"
  # shellcheck disable=SC2016 # jq source, not shell
  if [ -s "$cache" ]; then
    kept="$(jq -c --arg p "$p" --rawfile c "$cache" '(map(select(.project == $p) | "\(.owner)\u0000\(.raw)") | INDEX(.)) as $live
      | $c | split("\n")[] | fromjson? | select($live["\(.owner)\u0000\(.raw)"])')" || return 1
  fi
  [ "$DRY" = 1 ] && printf '%s' "${kept:+$kept$'\n'}" >"$cache"
  printf '%s' "$kept"
}

# answers_left <cache> <project> <lane> <rows>: an apply after a dry run writes only the answers
# that run kept, so the <rows> new or changed since are left for the next dry run, not asked
# afresh with no one to review them. True when it left any.
answers_left() {
  [ "$DRY" = 0 ] && [ "$4" -gt 0 ] && [ -s "$1" ] || return 1
  say "$2 ($3): $4 rows new or changed since the dry run left as they are; a dry run asks about them"
}

# answers_done <project> <cache> <refused before>: a dry run names its cache; an apply removes it,
# unless a write was refused since, so the retry writes the same verdicts rather than new ones.
answers_done() {
  if [ "$DRY" = 1 ]; then
    say "$1: answers kept in $2; the apply writes them, and deleting the file asks afresh"
  elif [ "$FAILED" -eq "$3" ]; then
    rm -f -- "$2"
  fi
}

# The rows board automation may touch: none of a profile with `automation = false`.
managed_board() { jq -c '.rows |= map(select(.automation != false)) | .projects |= map(select(.automation != false))
  | (.later, .waiting) |= ((. // []) | map(select(.automation != false)))'; }

# lane_batches <batch fn> <rows json>: each project and lane's rows, the most first, go to
# `<batch fn> <project> <lane> <batch json>` in batches `agent-core budget batch` sizes; a capped call is retried
# smaller and a budget stop ends the pass. rc 1 when a batch failed, EX_BUDGET on a budget stop.
lane_batches() {
  local fn="$1" rows="$2" p lane total off size r rc=0 pair
  local -a pairs
  jq_into pairs lines -r 'group_by([.project, .owner]) | sort_by(-length) | .[] | [.[0].project, .[0].owner] | @tsv' <<<"$rows" \
    || { feed_failed "the projects and lanes of the batch"; return 1; }
  for pair in "${pairs[@]}"; do
    IFS=$'\t' read -r p lane <<<"$pair"
    [ -n "$p" ] || continue
    local mine batch
    mine="$(jq -c --arg p "$p" --arg l "$lane" '[.[] | select(.project == $p and .owner == $l)] | sort_by(.line)' <<<"$rows")" \
      && total="$(jq length <<<"$mine")" || { feed_failed "$p ($lane) rows"; rc=1; continue; }
    off=0
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    while [ "$off" -lt "$total" ]; do
      size="$(agent-core budget batch "$NAME" "$INBOX_TRIAGE_MAX")"
      batch="$(jq -c --slurpfile o <(printf '%s\n' "$off") --slurpfile m <(printf '%s\n' "$size") '.[$o[0]:$o[0] + $m[0]]' <<<"$mine")" \
        || { feed_failed "$p ($lane) batch"; rc=1; break; }
      "$fn" "$p" "$lane" "$batch"; r=$?
      [ "$r" = "$EX_CAPPED" ] && [ "$size" -gt 1 ] && continue
      [ "$r" = "$EX_BUDGET" ] && break 2
      [ "$r" = 0 ] || rc=1
      off=$((off + size))
    done
  done
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
# Rust or bash: Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | carried by: outbox: inbox-triage asks and backlog passes in Rust | system: notes
