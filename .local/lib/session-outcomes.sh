# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# session-outcomes.sh - what a session actually did, measured against GitHub and the
# transcript's structure instead of judged from its tail. The eval judge scored 89% of
# October sections 10/10, so it cannot rank sessions; this can.
#
# Everything is counted from STRUCTURE (record types, tool_use ids, is_error, PR state),
# never from prose: a transcript that quotes "API Error" has not hit one.
#
# Output and checkpoint are the same file: $SO_OUT/<project>/YYYY-MM.jsonl, one line per
# session per observation; readers take the last per session_id (so_latest).
# Field meanings and the observation rule: .config/agentctl/DREAMING.md
# ("Session outcomes") in the private overlay.

# shellcheck source=origin-repo.sh
SO_LIB="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"
. "$SO_LIB/origin-repo.sh" || return 1
# shellcheck source=agent-store.sh
. "$SO_LIB/agent-store.sh" || return 1

# so_store_key MAP KEY - one PR-store key (host/owner/repo, or owner/repo) with a Forgejo alias host
# mapped to MAP's store host (agent-core forge::remote store_key). A key it
# cannot map is printed as given.
so_store_key() { fleet_forge store-key "$1" "$2"; }

# so_checkout_store_key CHECKOUT - the PR-store key of the repo CHECKOUT lands on (so_forgejo_repo, the rule
# agent-land shares): its Forgejo repo under the store's host, else origin's (store_name). rc 1, and nothing,
# when there is none: no origin, or a Forgejo-canonical clone with no Forgejo remote (a mirror-only clone,
# whose PRs the store does not hold). fleet-sessions, worktree gc and fleet-bench rules --changed read a
# checkout's PRs from the store under this key (agent-core forge::remote checkout_store_key).
so_checkout_store_key() {
  [ -n "${1:-}" ] && fleet_forge checkout-key "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" "$1"
}

# so_lesson_sigs [DIR] - the lessons that carry a sig, as one JSON array of {sig, since, claim,
# file}. A lesson opts in by ending with `<!-- sig:YYYY-MM-DD <regex> -->`: the regex (jq) matches
# the mistake as a Bash command, anchored so a grep for its words does not count, and the date is
# when the lesson was written. A transcript's read (fleet src/session_outcomes/reads) counts a hit only on a later day, so the
# session that wrote it is not its first recurrence. The same sig in several files is one lesson,
# dated by its first writing; a lesson's claim is its first bold span, without `#` (a tag on a row).
so_lesson_sigs() {
  local dir
  dir="${1:-${SO_LESSONS_DIR:-$(store_dir lessons)}}" || return 2
  { grep -H -- '<!-- sig:' "$dir"/*.md 2>/dev/null || true; } | jq -nR "$SO_CLAIM_JQ"'
    [inputs | capture("^(?<file>[^:]+):(?<line>.*)<!-- sig:(?<since>[0-9]{4}-[0-9]{2}-[0-9]{2}) (?<sig>.+?) -->")
     | {sig, since, file: (.file | split("/")[-1]), claim: (.line | claim)}]
    | group_by(.sig) | map(min_by(.since))'
}

# SO_CLAIM_JQ - jq `claim`: a lesson's line to its first bold span, after the bullet and a leading
# date, without `#` (a tag on a row), at most 120 chars.
SO_CLAIM_JQ='def claim: sub("^\\s*-\\s*"; "") | sub("^\\*\\*[0-9-]+\\*\\*:?\\s*"; "") | sub("^[0-9]{4}-[0-9]{2}-[0-9]{2}:?\\s*"; "")
  | ((capture("^\\*\\*(?<c>.+?)\\*\\*") | .c) // .) | gsub("#"; "") | .[0:120];'

# so_lesson_seen [DIR] - the lessons the dream sweep found again, as one JSON array of {title, seen,
# last, claim, file}. Dream marks a corroborated lesson `<!-- seen:N YYYY-MM-DD -->` and never edits
# its first line, the lesson key. Which lesson a marker is in, and its title, come from the lessons
# CLI's parser (`lessons fat --max 0` lists every lesson), never a second parse here; the highest N
# in a lesson wins (the later one on a tie). The title drops inline markers, so a marker edit never
# changes it; one entry per file and title. Fails when that listing does.
so_lesson_seen() {
  local dir f starts rows
  dir="${1:-${SO_LESSONS_DIR:-$(store_dir lessons)}}" || return 2
  rows=$(for f in "$dir"/*.md; do
    [ -f "$f" ] && grep -q -- '<!-- seen:' "$f" || continue
    starts=$("${SO_LESSONS_CMD:-$SO_LIB/../bin/lessons}" fat --max 0 "$f") || return 1
    [ -n "$starts" ] || continue
    LC_ALL=C awk -F'\t' -v file="${f##*/}" '
      function at(s) { sub(/.*:/, "", s); return s + 0 }
      FILENAME == "-" { st[++ns] = at($1); t = $3; gsub(/ *<!--[^>]*-->/, "", t); title[at($1)] = t; next }
      match($0, /<!-- seen:[0-9]+ [0-9-]+ -->/) {
        for (i = ns; i > 0 && st[i] > FNR; i--);
        if (!i) next
        split(substr($0, RSTART + 10, RLENGTH - 14), m, " ")
        s = st[i]
        if (m[1] + 0 >= n[s] + 0) { n[s] = m[1]; d[s] = m[2] }
      }
      END { for (s in n) printf "%s\t%s\t%s\t%s\n", file, n[s], d[s], title[s] }' - "$f" <<<"$starts"
  done) || return 1
  jq -nR "$SO_CLAIM_JQ"'[inputs | select(. != "") | split("\t")
    | {title: .[3], seen: (.[1] | tonumber), last: .[2], claim: (.[3] | claim), file: .[0]}]
    | group_by([.file, .title]) | map(max_by([.seen, .last]))' <<<"$rows"
}

# The forge PR reads (so_pr_view, so_forgejo_*) live in forge-pr.sh, which agent-queue sources alone.
# shellcheck source=forge-pr.sh
. "$SO_LIB/forge-pr.sh" || return 1

# --- rework: a fix that rewrote a change's lines soon after it landed. How it is read, and what a
# candidate and a verified one are: fleet src/session_outcomes/run/rework. These two are the windows
# `rework` prints its counts over.
SO_REWORK_DAYS=7
: "${SO_REWORK_VERIFY_DAYS:=30}"

# so_newest - stdin: outcome rows. stdout: the newest observation of each session, one JSON line
# each: the one ranking every so_latest reader shares. It streams and keeps one row per session, so
# its memory follows the sessions, not the store: a slurp of the whole store was the largest process
# in the morning briefing that systemd-oomd killed (ar-9309). On a tie the later row wins, and the
# sessions come out in session_id order, as the slurp's max_by and group_by gave them.
so_newest() {
  jq -cn 'reduce inputs as $r ({}; ($r.session_id | tojson) as $k
            | if .[$k] == null or [$r.observed, $r.updated] >= [.[$k].observed, .[$k].updated]
              then .[$k] = $r else . end)
          | [.[]] | sort_by(.session_id) | .[]'
}

# so_latest OUT_DIR - the newest observation of every session, one JSON line each. Prints nothing
# (and succeeds) when no outcome has been written yet.
so_latest() {
  compgen -G "$1/*/*.jsonl" >/dev/null || return 0
  cat "$1"/*/*.jsonl | so_newest
}
