#!/usr/bin/env bash
# agentctl-inbox-triage lib: the intake sweep's kept answers, for the human's review-then-apply.
# A plain --dry-run keeps each answer it printed, one per waiting line, in intake_cache of the line's
# source (the outbox or a project's inbox): the model's route answer, or `typed` for a line filed as
# written. --report prints them, --change sets one to the human's answer, and `apply [--only <hash>]`
# files the ones whose line still waits byte for byte the same through route and file_line, as a
# sweep files them; every other line is left as it is, unasked. A dry run or sweep replays a kept
# answer too, so a reviewed or changed answer is never asked again.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# intake_cache <source>: one source's kept answers, `{from, raw, text, hash, answer}` a line. No
# owner, as its rows have none, so answers_kept, the --backlog helper, prunes them by raw.
intake_cache() { triage_cache intake "$1"; }

# intake_hash <source> <raw>: a line's short name, which --report prints and --only and --change take;
# is_hash <word>: true when the word has that shape.
intake_hash() { printf '%s\t%s' "$1" "$2" | sha1sum | cut -c1-10; }
is_hash() { [[ "$1" =~ ^[0-9a-f]{10}$ ]]; }

# The one key of a waiting line, by source and raw, in every jq program here.
INTAKE_KEY_JQ='def key: "\(.from)\u0000\(.raw)";'

# intake_sources: the sources an intake cache is kept for (--project: that one only).
intake_sources() {
  local f s
  for f in "$INBOX_STATE"/inbox-triage/intake-*.jsonl; do
    [ -s "$f" ] || continue
    s="${f##*/intake-}"; s="${s%.jsonl}"
    [ -z "$ONLY" ] || [ "$s" = "$ONLY" ] || continue
    printf '%s\n' "$s"
  done
}

# intake_find <hash>: the cache that keeps the answer <hash>, or fails.
intake_find() {
  local s c
  while IFS= read -r s; do
    c="$(intake_cache "$s")"
    grep -qF "\"hash\":\"$1\"" "$c" && { printf '%s\n' "$c"; return 0; }
  done < <(intake_sources)
  return 1
}

# intake_rows <lines json> <source>: the lines of <source> as answers_kept reads its rows.
intake_rows() { jq -c --arg s "$2" '[.[] | select(.from == $s) | {project: .from, raw}]' <<<"$1"; }

# intake_put: answers kept, one `<source> US <raw> US <text> US <answer json> NUL` record each on
# stdin, each replacing any answer its line had, one rewrite per cache.
intake_put() {
  local from raw text answer h c
  local -A add=() drop=()
  while IFS=$'\x1f' read -r -d '' from raw text answer; do
    h="$(intake_hash "$from" "$raw")"
    add[$from]+="$(jq -cn --arg f "$from" --arg r "$raw" --arg t "$text" --arg h "$h" --slurpfile a <(printf '%s\n' "$answer") \
      '{from: $f, raw: $r, text: $t, hash: $h, answer: $a[0]}')"$'\n'
    drop[$from]+=" $h"
  done
  for from in "${!add[@]}"; do
    c="$(intake_cache "$from")"
    mkdir -p "${c%/*}"
    # shellcheck disable=SC2016 # jq source, not shell
    { [ ! -s "$c" ] || jq -cR --arg h "${drop[$from]} " 'fromjson? | select(.hash as $x | $h | contains(" \($x) ") | not)' "$c"
      printf '%s' "${add[$from]}"; } >"$c.tmp" && mv -- "$c.tmp" "$c"
  done
}

# intake_keep <lines json> <answer lines>: route's model answers, each kept for the line it answers
# (the first per line, as route applies it). A dup of a line above keeps that line's key as
# line_key, since the replay numbers its lines afresh. An `ask` is not kept: replayed, it would post
# the which-project ask again, so the next dry run asks the model.
intake_keep() {
  # shellcheck disable=SC2016 # jq source, not shell
  jq -jRn --slurpfile l <(printf '%s' "$1") "$INTAKE_KEY_JQ"'$l[0] as $l | [inputs | fromjson?
    | select(type == "object" and (.n | type) == "number" and .n >= 1 and .action != "ask") | $l[(.n | floor) - 1] as $x | select($x)
    | (if (.line | type) == "number" and .line >= 1 then $l[(.line | floor) - 1] else null end) as $y
    | {from: $x.from, raw: $x.raw, text: $x.text, answer: (del(.n, .line) + (if $y then {line_key: ($y | key)} else {} end))}]
    | unique_by([.from, .raw])[] | .from, "\u001f", .raw, "\u001f", .text, "\u001f", (.answer | tojson), "\u0000"' <<<"$2" | intake_put
}

# file_typed <source> <raw> <text>: a typed line filed as written, `typed` its why; a dry run keeps
# that as its answer. One the board's intake refuses waits in its inbox; one the agent
# board's door refuses (no brief, size L, #plan) is left there for the planner. A writer's line
# reaches here only as a fleet-bench keyed red (KEYED_JQ): its row lives on the agent board, where
# triage reads it by key, and is no one's want, so it carries no channel, as route's does.
file_typed() {
  local to
  [ "$DRY" = 0 ] || printf '%s\x1f%s\x1f%s\x1f%s\0' "$1" "$2" "$3" '{"action":"typed"}' | intake_put
  if is_session "$3"; then to=(--owner agent); else to=(--want "$(want_channel "$1")"); fi
  file_line "$1" "$2" "$3" "${to[@]}" --why typed
  case $? in
    "$GATE_RC") say "$1: left in place, the board's intake refused it: $2" ;;
    "$DOOR_RC") leave_for_plan "$1" "$2" "$3" "$1" agent "the door: $DOOR_WHY; typed" || true ;;
  esac
}

# intake_kept <lines json>: the kept answers (--only: those named) of the lines given, one a line. A
# dry run prunes each cache to its lines still waiting (answers_kept).
intake_kept() {
  local s c rows kept out=''
  local -a sources
  jq_into sources lines -r '[.[].from] | unique[]' <<<"$1" || { feed_failed "the lines' sources"; return 1; }
  for s in "${sources[@]}"; do
    c="$(intake_cache "$s")"
    [ -s "$c" ] || continue
    rows="$(intake_rows "$1" "$s")" && kept="$(answers_kept "$c" "$s" <<<"$rows")" || { feed_failed "$s's kept answers"; return 1; }
    out+="$kept"$'\n'
  done
  jq -c --arg h "$ONLY_HASHES" 'select($h == "" or (.hash as $x | " \($h) " | contains(" \($x) ")))' <<<"$out"
}

# The replay of kept answers over the lines given ($l): the typed ones, the route ones as lines and
# answer lines numbered afresh (a dup of a line above takes that line's new number; one whose line
# is not replayed is not), and the rest, the lines no replayed answer covers: a line written twice
# has one answer, so its second copy is in the rest.
# shellcheck disable=SC2016 # jq source, not shell
INTAKE_REPLAY_JQ="$INTAKE_KEY_JQ"'
  ($l[0] | INDEX(key)) as $by
  | [.[] | . as $e | $by[$e | key] | select(.) | {line: ., answer: $e.answer}]
  | map(select(.answer.action == "typed")) as $t | (. - $t) as $m
  | ($m | map(.line | key)) as $mk
  | [$m[] | select((.answer.line_key // "") as $lk | $lk == "" or ($mk | index($lk)) != null)] as $r
  | ($r | map(.line | key)) as $keys
  | ([$r[], $t[]] | map(.line | key)) as $done
  | {typed: [$t[].line], lines: [$r[].line],
     answers: [range(0; $r | length) as $k | $r[$k].answer | (.line_key // "") as $lk | del(.line_key) + {n: ($k + 1)}
       | if $lk == "" then . else . + {line: ((($keys | index($lk)) // -1) + 1)} end | tojson],
     rest: [$l[0] | to_entries | group_by(.value | key)[]
       | if (.[0].value | key) as $x | $done | index($x) != null then .[1:] else . end | .[]] | sort_by(.key) | map(.value)}'

# intake_replayed <lines json> <board json>: the kept answers of the lines given, filed as a sweep
# files them (typed ones by file_typed, the rest by route with no model call); INTAKE_REST holds the
# lines with none.
intake_replayed() {
  local kept replay rest rc=0 from raw text feed
  INTAKE_REST="$1"
  compgen -G "$(intake_cache '*')" >/dev/null || return 0   # no cache: the sweep's every pass, so no jq
  kept="$(intake_kept "$1")" || return 1
  if [ -n "$kept" ]; then
    replay="$(jq -sc --slurpfile l <(printf '%s' "$1") "$INTAKE_REPLAY_JQ" <<<"$kept")" || return 1
    rest="$(jq -ce .rest <<<"$replay")" || { feed_failed "the lines left after the replay"; return 1; }
    INTAKE_REST="$rest"
    feed="$(jq_feed -j '.typed[] | .from, "\u001f", .raw, "\u001f", .text, "\u0000"' <<<"$replay")" \
      || { feed_failed "the replayed typed lines"; return 1; }
    while IFS=$'\x1f' read -r -d '' from raw text; do
      file_typed "$from" "$raw" "$text"
    done <"$feed"
    rm -f -- "$feed"
    [ "$(jq '.lines | length' <<<"$replay")" = 0 ] \
      || route "$(jq -c .lines <<<"$replay")" "$2" "$(jq -r '.answers[]' <<<"$replay")" || rc=1
  fi
  # A sweep or apply that files drops the answers of lines that no longer wait; a dry run's
  # intake_kept already did.
  [ "$DRY" = 1 ] || intake_prune || rc=1
  return "$rc"
}

# intake_live: the lines waiting in each source an intake cache is kept for, as pass reads them
# (project_inbox). A failed read fails, so a broken notes never prunes an answer.
intake_live() {
  local s got all=''
  while IFS= read -r s; do
    if [ "$s" = outbox ]; then
      got="$(notes outbox list --json 2>/dev/null | jq -c '[.[] | {from: "outbox", raw, text}]')" || { say "notes outbox list failed"; return 1; }
    else
      got="$(project_inbox "$s")" || return 1
    fi
    all+="$got"$'\n'
  done < <(intake_sources)
  jq -sc 'add // []' <<<"$all"
}

# intake_prune: each cache rewritten to the answers whose line still waits; an empty one goes.
intake_prune() {
  local live s c kept
  live="$(intake_live)" || return 1
  while IFS= read -r s; do
    c="$(intake_cache "$s")"
    kept="$(intake_rows "$live" "$s")" && kept="$(answers_kept "$c" "$s" <<<"$kept")" || { feed_failed "$s's kept answers"; return 1; }
    if [ -n "$kept" ]; then printf '%s\n' "$kept" >"$c"; else rm -f -- "$c"; fi
  done < <(intake_sources)
}

# intake_apply_pass: the apply, sweep's one pass: the kept answers (--only: those named) whose line
# still waits, filed; every other line is left as it is, with no model call. A project switched
# #inbox/off is left too, as pass leaves it, its answers kept for when it is back on.
intake_apply_pass() {
  local live h rc=0 left off
  for h in $ONLY_HASHES; do intake_find "$h" >/dev/null || { say "no kept answer $h; --report lists them"; rc=1; }; done
  read_board || return 1
  off="$(inbox_off)" || return 1
  live="$(intake_live)" || return 1
  live="$(jq -c --arg off "$off" '[.[] | select(.from as $f | $off | split("\n") | index($f) | not)]' <<<"$live")"
  intake_replayed "$live" "$(managed_board <<<"$BOARD")" || rc=1
  left="$(jq length <<<"$INTAKE_REST")"
  [ -n "$ONLY_HASHES" ] || [ "$left" = 0 ] || say "$left waiting lines have no kept answer and are left; a --dry-run asks about them"
  return "$rc"
}

# intake_change <hash> <answer json>: the human's answer for one kept line, in place of the model's:
# file (rows: other words; project: another), dup (id), skip, improvement or idea, with a why. Writes only
# the cache; `apply --only <hash>` files it. A new project drops the model's own-words pick, and a new
# action or id its dup of a line above, so neither overrides the change. A typed line changed becomes
# a file of its own words unless the change gives others, so route files it as changed.
intake_change() {
  local f
  # shellcheck disable=SC2016 # jq source, not shell
  jq -e 'type == "object" and ((keys - ["action", "project", "lane", "rows", "id", "why", "plan"]) == [])
    and ((.action // "file") | IN("file", "dup", "skip", "improvement", "idea"))
    and ((.rows // []) | type == "array" and all(type == "string"))' <<<"$2" >/dev/null 2>&1 \
    || { say "--change takes a JSON object of action (file, dup, skip, improvement, idea), project, lane, rows, id, why, plan"; return 2; }
  f="$(intake_find "$1")" || { say "no kept answer $1; --report lists them"; return 1; }
  # shellcheck disable=SC2016 # jq source, not shell
  jq -cR --arg h "$1" --slurpfile c <(printf '%s\n' "$2") 'fromjson? | if .hash != $h then . else . as $e |
    .answer = ((.answer + {why: "changed on review"} + $c[0] + {by: "human"})
      | if .action == "typed" then .action = "file" else . end
      | if .action == "file" and (.rows // []) == [] then .rows = [$e.text] else . end
      | if $c[0] | has("project") then del(.own) else . end
      | if ($c[0] | has("action")) or ($c[0] | has("id")) then del(.line_key) else . end) end' "$f" >"$f.tmp" \
    && mv -- "$f.tmp" "$f" || { say "answer $1 not changed"; return 1; }
  say "answer $1 changed; apply --only $1 files it"
}

# The words of a kept answer, as the report and its --json print them: `says` on one cache entry.
# shellcheck disable=SC2016 # jq source, not shell
INTAKE_SAYS_JQ='def says: .from as $f | .answer | .action as $x
  | (if $x == "typed" then "file as written"
    elif $x == "file" then "file on \(if (.project // "") == "" then $f else .project end)\(if .lane == "agent" then " (agent)" else "" end): \((.rows // []) | join(" + "))"
    elif $x == "dup" then "dup of \(if (.line_key // "") != "" then "the line " + (.line_key | split("\u0000") | last) else .id // "no row" end)"
    else $x end)
  + (if .by == "human" then " (changed\(if (.why // "") | IN("", "changed on review") then "" else ": " + .why end))"
    elif $x != "typed" and (.why // "") != "" then " (\(.why))" else "" end);'

# intake_report: the kept answers of every source by source, each line's hash, answer and words, for
# a person to review before the apply. No model call and no write; an answer whose line changed or
# went since is not shown, since the apply leaves it too. With JSON=1 (--report --json, agent-web's
# Intake view through hub_core::intake_review): one array of `{from, raw, text, hash, answer, says}`.
intake_report() {
  local live kept
  live="$(intake_live)" || return 1
  kept="$(intake_kept "$live")" || return 1
  if [ "$JSON" = 1 ]; then jq -cs "$INTAKE_SAYS_JQ"' map(. + {says: says})' <<<"$kept"; return; fi
  # shellcheck disable=SC2016 # jq source, not shell
  # bounded: a number, flag or timestamp
  jq -rs --argjson n "$(jq length <<<"$live")" --arg today "$(date +%F)" "$INTAKE_SAYS_JQ"'
    def cell: tostring | gsub("[|\n]"; "/");
    "# Intake answers, \($today)", "",
    "Kept answers: \(length) of the \($n) lines waiting where a dry run kept any. `apply --only <hash>` files one; `--change <hash> <json>` sets your own answer first.",
    (group_by(.from)[] | "", "## \(.[0].from)", "", "| hash | answer | line |", "|---|---|---|",
      (.[] | "| \(.hash) | \(says | cell) | \(.text | cell) |"))' <<<"$kept"
}
# Rust or bash: Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | carried by: outbox: inbox-triage asks and backlog passes in Rust | system: notes
