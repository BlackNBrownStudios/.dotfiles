# shellcheck shell=bash
# shared.sh - the helpers route.sh, ask.sh and intake.sh share with agentctl-inbox-triage (moved from backlog.sh, ar-12116).
# Sourced by agentctl-inbox-triage, whose say, proof_why, jq_feed and DRY it uses.

# pt <project> <lane> <ptask args...>: one ptask write on a lane, or its echo under --dry-run.
pt() {
  local p="$1" lane="$2"; shift 2
  local -a on=()
  [ "$lane" = agent ] && on=(--owner agent)
  if [ "$DRY" = 1 ]; then printf 'would run: notes ptask'; printf ' %q' "$p" "${on[@]}" "$@"; echo; return 0; fi
  notes ptask "$p" "${on[@]}" "$@" >/dev/null || { say "$p ($lane): refused: $*"; proof_why "$p ($lane): ptask refused an edit"; FAILED=$((FAILED + 1)); return 1; }
}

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

# The rows board automation may touch: none of a profile with `automation = false`.
managed_board() { jq -c '.rows |= map(select(.automation != false)) | .projects |= map(select(.automation != false))
  | (.later, .waiting) |= ((. // []) | map(select(.automation != false)))'; }
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes
