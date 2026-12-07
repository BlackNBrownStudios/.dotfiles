#!/usr/bin/env bash
# agentctl-inbox-triage lib: what the --priority, --link and intake passes share: pt, the answer caches, managed_board, lane_batches.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# pt <project> <lane> <ptask args...>: one ptask write on a lane, or its echo under --dry-run.
pt() {
  local p="$1" lane="$2"; shift 2
  local -a on=()
  [ "$lane" = agent ] && on=(--agent)
  if [ "$DRY" = 1 ]; then printf 'would run: notes ptask'; printf ' %q' "$p" "${on[@]}" "$@"; echo; return 0; fi
  notes ptask "$p" "${on[@]}" "$@" >/dev/null || { say "$p ($lane): refused: $*"; proof_why "$p ($lane): ptask refused an edit"; FAILED=$((FAILED + 1)); return 1; }
}

# triage_cache <kind> <project>: the one path of a dry run's kept answers, `<kind>-<project>.jsonl` in
# the state dir: link_cache and intake_cache (lib/intake.sh) are its kinds.
triage_cache() { printf '%s/inbox-triage/%s-%s.jsonl' "$INBOX_STATE" "$1" "$2"; }

# answers_kept <cache> <project>: the cached --dry-run answers (one JSON object a line) whose row,
# by lane and raw, is still among the rows on stdin (a JSON array; those of <project> count), one
# a line. A line cut short (a run killed mid-write) is dropped alone, never the whole cache. A dry
# run rewrites the cache to those, and appends its new answers after. The rows go in on stdin and
# the answers as a file: either can pass the 128 KB an argument holds.
answers_kept() {
  local cache="$1" p="$2" kept=''
  mkdir -p "$(dirname "$cache")"
  # shellcheck disable=SC2016 # jq source, not shell
  [ -s "$cache" ] && kept="$(jq -c --arg p "$p" --rawfile c "$cache" '(map(select(.project == $p) | "\(.lane)\u0000\(.raw)") | INDEX(.)) as $live
    | $c | split("\n")[] | fromjson? | select($live["\(.lane)\u0000\(.raw)"])')"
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
  | .later |= ((. // []) | map(select(.automation != false)))'; }

# lane_batches <batch fn> <rows json>: each project and lane's rows, the most first, go to
# `<batch fn> <project> <lane> <batch json>` in batches budget_batch sizes; a capped call is retried
# smaller and a budget stop ends the pass. rc 1 when a batch failed, EX_BUDGET on a budget stop.
lane_batches() {
  local fn="$1" rows="$2" p lane total off size r rc=0
  while IFS=$'\t' read -r p lane; do
    [ -n "$p" ] || continue
    local mine; mine="$(jq -c --arg p "$p" --arg l "$lane" '[.[] | select(.project == $p and .lane == $l)] | sort_by(.line)' <<<"$rows")"
    total="$(jq length <<<"$mine")"; off=0
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    while [ "$off" -lt "$total" ]; do
      size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
      "$fn" "$p" "$lane" "$(jq -c --argjson o "$off" --argjson m "$size" '.[$o:$o + $m]' <<<"$mine")"; r=$?   # bounded: o and m are an offset and a batch size
      [ "$r" = "$CALLS_RC_CAPPED" ] && [ "$size" -gt 1 ] && continue
      [ "$r" = "$EX_BUDGET" ] && break 2
      [ "$r" = 0 ] || rc=1
      off=$((off + size))
    done
  done < <(jq -r 'group_by([.project, .lane]) | sort_by(-length) | .[] | [.[0].project, .[0].lane] | @tsv' <<<"$rows")
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
