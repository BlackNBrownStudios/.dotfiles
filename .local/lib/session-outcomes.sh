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

# so_canon_ready - rc 0 when so_canon_init's values are in the environment (one check for every reader)
so_canon_ready() { [ -n "${SO_CANON_ALIASES:-}" ]; }
# so_canon_init MAP - the store host and the alias list, read once per run (so_store_key and so_rework_repos
# read them from SO_CANON_STORE and SO_CANON_ALIASES). An unreadable MAP is rc 1; no MAP file
# is no store host, so nothing is rewritten.
so_canon_init() {
  SO_CANON_STORE=""
  [ ! -e "$1" ] || SO_CANON_STORE="$(jq -r '.forges.forgejo // ""' "$1")" || return 1
  local hosts
  hosts=$(so_forgejo_hosts) || return 1
  SO_CANON_ALIASES="$(printf '%s\n' "$hosts" | jq -Rc 'ascii_downcase | [splits("\\s+")] | map(select(. != ""))')" || return 1
  export SO_CANON_STORE SO_CANON_ALIASES
}
# so_store_key MAP KEY - one PR-store key (host/owner/repo, or owner/repo) with a Forgejo alias host
# mapped to MAP's store host (agent-core forge::remote store_key; `fleet-forge canon-claims` maps a claim list). A key it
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

# so_mapped_repos MAP - the PR-store keys of the repos the project map lists, one per line, lower-cased:
# a tracker's Forgejo slug on the `forges.forgejo` host, else its GitHub slug. A tracker with both is
# Forgejo-canonical, so its GitHub slug is the mirror and is not expected in the store. A claim in a
# repo named here that the store does not hold is a gap in the store's list, not a stray URL.
so_mapped_repos() {
  jq -r '(.forges.forgejo // "") as $h | (.trackers // {})[] | select(type == "object")
         | if .forgejo then (if $h != "" then "\($h)/\(.forgejo)" else empty end) else (.github // empty) end
         | ascii_downcase' "$1"
}

# so_lesson_sigs [DIR] - the lessons that carry a sig, as one JSON array of {sig, since, claim,
# file}. A lesson opts in by ending with `<!-- sig:YYYY-MM-DD <regex> -->`: the regex (jq) matches
# the mistake as a Bash command, anchored so a grep for its words does not count, and the date is
# when the lesson was written. A transcript's read (fleet src/session_outcomes/reads) counts a hit only on a later day, so the
# session that wrote it is not its first recurrence. The same sig in several files is one lesson,
# dated by its first writing; a lesson's claim is its first bold span, without `#` (a tag on a row).
# No lesson file is `[]`; a file or folder that does not read fails, after the lessons that did read.
so_lesson_sigs() {
  local dir f lines rc=0
  dir="${1:-${SO_LESSONS_DIR:-$(store_dir lessons)}}" || return 2
  # A dangling link is a lesson that does not read; only a glob that matched nothing is no lesson.
  f=("$dir"/*.md); [ -e "${f[0]}" ] || [ -L "${f[0]}" ] || f=(/dev/null)
  [ ! -d "$dir" ] || [ -r "$dir" ] || rc=1
  lines=$(grep -H -- '<!-- sig:' "${f[@]}") || [ $? -eq 1 ] || rc=1
  jq -nR "$SO_CLAIM_JQ"'
    [inputs | capture("^(?<file>[^:]+):(?<line>.*)<!-- sig:(?<since>[0-9]{4}-[0-9]{2}-[0-9]{2}) (?<sig>.+?) -->")
     | {sig, since, file: (.file | split("/")[-1]), claim: (.line | claim)}]
    | group_by(.sig) | map(min_by(.since))' <<<"$lines" && return "$rc"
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

# so_pr_index FINAL_DAYS - stdin: the PR store's rows for ONE repo (`schedules-sync prs`). stdout:
# {"<number>": {state, merged_at, merge_oid, reverted, links}}. links are the claude.ai/code session
# ids the body names, the link Claude Code's attribution puts in every PR it opens (store session-links
# reads the same id from the session's side); the store parses them, and what a PR reverts, once.
# reverted = a merged PR, merged within FINAL_DAYS after this one, that is titled
# `Revert "<title>"` (GitHub's button), has a title or body line where a revert word comes
# before `#N` ("Reverts #240", `Revert "x (#5)"`), or says "This reverts commit <sha>" of
# this PR's merge commit (schedules-sync revert_of). A revert pushed without a PR is not seen.
so_pr_index() {
  # bounded: a number, flag or timestamp
  jq -c --argjson days "$1" '
    [ .[] | select(.state == "MERGED" and .revert != null and .merged_at != null)
      | {number, at: (.merged_at | fromdateiso8601), title: .revert.title, refs: .revert.prs, shas: .revert.shas} ] as $rev
    | map(. as $p
        | { key: ($p.number | tostring),
            value: { state: $p.state, merged_at: $p.merged_at, merge_oid: $p.merge_sha, links: ($p.links // []),
                     reverted: ( $p.state == "MERGED" and $p.merged_at != null
                       and (($p.merged_at | fromdateiso8601) as $at
                            | ($p.merge_sha // "") as $oid
                            | any($rev[];
                                .number != $p.number
                                and (.at - $at) >= 0 and (.at - $at) <= $days * 86400
                                and (.title == $p.title
                                     or (.refs | index($p.number)) != null
                                     or ($oid != "" and any(.shas[]; . as $s | $oid | startswith($s))))))) } })
    | from_entries'
}

# --- rework: a fix that rewrote a change's lines soon after it landed (the 2026-11 landscape
# review's method, after arXiv 2609.26847). A fix is a commit whose subject starts fix, revert or
# hotfix. Blame at its parent names the commit that last wrote each code line it deleted or
# changed (SO_REWORK_NONCODE_RE: docs, data and lockfiles are not code). A change a fix rewrote
# within SO_REWORK_DAYS (7) is a rework CANDIDATE; one a fix rewrote within SO_REWORK_VERIFY_DAYS (30) whose message names
# it, as its PR (#N) or its sha, is VERIFIED. A candidate is a lead, never a defect: a fix often
# rewrites lines it did not find wrong. The human samples the verified label (`rework --sample`).
# A PR merged with a merge commit is read by that commit alone, so its branch's lines are not seen.
: "${SO_REWORK_DAYS:=7}" "${SO_REWORK_VERIFY_DAYS:=30}"
SO_REWORK_FIX_RE='^(fix|revert|hotfix)([^a-z0-9_]|$)'   # on the lowercased subject
# A path blame skips: docs and data, and the lockfiles a dependency fix regenerates.
SO_REWORK_NONCODE_RE='([.](md|json|jsonl|txt|lock|lockb)|(^|/)(pnpm-lock[.]yaml|go[.]sum))$'

# so_rework_fixes DIR REF SINCE UNTIL - one JSON line per fix commit on REF committed in
# (SINCE, UNTIL] that rewrote a code line: {fix, at, msg, intros: [the commits blame names]}.
so_rework_fixes() {
  local dir="$1" ref="$2" sha at subj msg intros
  git -C "$dir" log "$ref" --no-merges --since="@$3" --until="@$4" -z --format='%H%x1f%ct%x1f%s%x1f%B' |
  while IFS=$'\x1f' read -r -d '' sha at subj msg; do
    [[ "${subj,,}" =~ $SO_REWORK_FIX_RE ]] || continue
    # Header lines are read only between `diff --git` and the first hunk: a deleted line
    # reading "-- a/x" shows as "--- a/x" in a hunk. One blame per file, with every range.
    intros=$(git -C "$dir" -c core.quotePath=false show -U0 --format= -M --no-ext-diff "$sha" 2>/dev/null |
      awk -v skip="$SO_REWORK_NONCODE_RE" '/^diff --git / { h = 1; p = ""; next }
           h && /^--- a\// { p = substr($0, 7); next }
           h && /^--- / { p = ""; next }
           /^@@ / { h = 0
                    if (p == "" || p ~ skip) next
                    split($2, a, ","); s = substr(a[1], 2); n = (2 in a) ? a[2] : 1
                    if (n > 0) r[p] = r[p] " -L " s "," (s + n - 1) }
           END { for (p in r) print p "\t" r[p] }' |
      while IFS=$'\t' read -r path ranges; do
        # shellcheck disable=SC2086  # ranges is a list of -L flags
        git -C "$dir" blame --root -s -l $ranges "$sha^" -- "$path" 2>/dev/null | awk '{ sub(/^\^/, "", $1); print $1 }'
      done | sort -u)
    [ -n "$intros" ] || continue
    # bounded: a number, flag or timestamp
    jq -nc --arg fix "$sha" --argjson at "$at" --arg msg "$msg" --arg i "$intros" \
      '{fix: $fix, at: $at, msg: $msg, intros: ($i | split("\n") | map(select(length > 0 and . != $fix)))}'
  done
}

# so_rework_index DIR - stdin: so_rework_fixes lines. stdout: one object keyed by the sha of each
# change a fix rewrote within SO_REWORK_VERIFY_DAYS after it was committed (a squash merge's
# commit time is its merge time): [{fix, subject, days, named}], named when the fix's message
# names the change's PR (`#N` from its `(#N)` subject) or a prefix of its sha.
so_rework_index() {
  local dir="$1" fixes shas
  fixes=$(jq -sc .) || return 1
  shas=$(jq -r '.[].intros[]' <<<"$fixes" | sort -u)
  # An empty --stdin would log HEAD.
  [ -n "$shas" ] || { printf '{}\n'; return 0; }
  so_rework_commits "$dir" --no-walk=unsorted --stdin <<<"$shas" |
    # bounded: a numeric setting
    jq -cn --slurpfile fixes <(printf '%s\n' "$fixes") --argjson vd "$SO_REWORK_VERIFY_DAYS" '
      ([inputs] | INDEX(.sha)) as $c
      | [ $fixes[0][] | . as $f | .intros[] | ($c[.] // empty)
          | select(.at < $f.at and ($f.at - .at) <= $vd * 86400)
          | (.s | capture("\\(#(?<n>[0-9]+)\\)$").n // null) as $pr
          | .sha as $sha
          | { intro: $sha, fix: $f.fix, subject: ($f.msg | split("\n")[0]),
              days: ((($f.at - .at) / 8640 | ceil) / 10),
              named: (($pr != null and ($f.msg | test("#" + $pr + "(?![0-9])")))
                      or any($f.msg | scan("\\b[0-9a-f]{7,40}\\b"); . as $p | $sha | startswith($p))) } ]
      | group_by(.intro) | map({key: .[0].intro, value: map(del(.intro))}) | from_entries'
}

# so_rework_commits DIR GIT-LOG-ARGS... - one JSON line per commit `git log` lists: {sha, at, s
# (subject), fix (a fix commit by SO_REWORK_FIX_RE)}.
so_rework_commits() {
  git -C "$1" log "${@:2}" --format='%H %ct %s' |
    jq -cR --arg re "$SO_REWORK_FIX_RE" '
      capture("^(?<sha>[0-9a-f]+) (?<at>[0-9]+) (?<s>.*)$") | .at |= tonumber | .fix = (.s | ascii_downcase | test($re))'
}

# so_rework_repos MAP - one `<store key><TAB>dir` line per project-map checkout whose origin is on
# GitHub (owner/repo) or on a Forgejo alias host (host/owner/repo under the store's host, so_store_key),
# so a PR's repo finds the clone blame and attribution run in. Why: GitHub alone left every Forgejo PR's
# project null, 214 rows from home-config, bnb-game-servers and audio (ar-883). Any other host is left out.
so_rework_repos() {
  local dir repo host
  so_canon_ready || so_canon_init "$1" || return 1
  jq -r '.paths // {} | keys[]' "$1" 2>/dev/null | while IFS= read -r dir; do
    if ! repo=$(origin_repo "$dir" github.com); then
      host=$(origin_host "$dir") && [ -n "$host" ] && repo=$(origin_repo "$dir") || continue
      repo=$(so_store_key "$1" "$host/$repo")
      [ -n "${SO_CANON_STORE:-}" ] && [[ "${repo,,}" == "${SO_CANON_STORE,,}"/* ]] || continue
    fi
    printf '%s\t%s\n' "$repo" "$dir"
  done
}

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

# so_latest OUT_DIR [SINCE IDS_FILE] - the newest observation of every session, one JSON line each.
# Prints nothing (and succeeds) when no outcome has been written yet. With SINCE (epoch seconds),
# only the sessions with a row updated at or after it and those IDS_FILE names, one id a line:
# every row of each, so its newest is the one the full read picks, and a reader that keeps only
# rows updated since SINCE loses nothing. One awk reads the store twice before jq parses anything
# (agentctl-session-outcomes ended, which the Sessions table runs on each refresh: 0.6 s against
# 2.4 s for the full read of 90 MB at load 10, ar-7554). A row with no updated_epoch number counts
# as new, and a row is kept for any session_id it names, so the guess only ever keeps too much: a
# session neither named nor new may come back with some of its rows, all older than SINCE.
so_latest() {
  local out="$1" since="${2:-}" ids="${3:-/dev/null}"
  compgen -G "$out/*/*.jsonl" >/dev/null || return 0
  if [ -z "$since" ]; then
    cat "$out"/*/*.jsonl | so_newest
    return
  fi
  # shellcheck disable=SC2016 # awk's own fields
  LC_ALL=C awk -v since="$since" '
    function sids(line,   p, n, s) {
      n = 0
      while ((p = index(line, "\"session_id\":")) > 0) {
        line = substr(line, p + 13); sub(/^ */, "", line)
        if (substr(line, 1, 1) == "\"") { s = substr(line, 2); p = index(s, "\""); if (p > 0) id[++n] = substr(s, 1, p - 1) }
      }
      return n
    }
    function newest(line,   p, e, v) {
      e = -1
      while ((p = index(line, "\"updated_epoch\":")) > 0) {
        line = substr(line, p + 16); v = line; sub(/^ */, "", v)
        if (match(v, /^[0-9]+/)) { v = substr(v, 1, RLENGTH) + 0; if (v > e) e = v }
      }
      return e
    }
    pass == 0 { want[$0] = 1; next }
    pass == 1 { e = newest($0); if (e < 0 || e >= since) { n = sids($0); for (i = 1; i <= n; i++) want[id[i]] = 1 }; next }
    { n = sids($0); for (i = 1; i <= n; i++) if (id[i] in want) { print; next } }
  ' pass=0 "$ids" pass=1 "$out"/*/*.jsonl pass=2 "$out"/*/*.jsonl | so_newest
}

# so_latest_of OUT PREFIX - so_latest for the sessions whose id starts with PREFIX alone: grep picks
# their lines before jq parses anything, so one card reads its own rows, not the whole store (20 ms
# against 1 s on 29 MB, 2026-11-13). A line naming the prefix only in a nested field gets through
# grep; the caller's select on .session_id drops it.
so_latest_of() {
  local out="$1" p="$2"
  [[ "$p" =~ ^[0-9A-Za-z-]+$ ]] || return 1
  compgen -G "$out/*/*.jsonl" >/dev/null || return 0
  cat "$out"/*/*.jsonl | { grep -E "\"session_id\": *\"$p" || :; } | so_newest
}

# so_friction_def - the ONE ranking every reader uses: a sort key for "look at this
# session first", not a grade (an idle session scores 0 like a perfect one). A revert
# undoes shipped work (5); a PR closed unmerged or a written-down correction is redirected
# work (2); an interrupt, rejected tool call, API error, shepherd nudge or CI red before a
# merge is friction (1): pipeline-eval found nudges and reds are rework worth scoring.
# tool_errors stay out: failed commands are how work gets done. Minutes, cost and
# escalations stay on the card and out of the sum: they measure size, not friction.
# friction_terms is the one list of [weight, count, words]: friction sums it and why
# reads it out (`worst`, `card`), so the words always add up to the number.
so_friction_def() {
  cat <<'EOF'
def in_project($p): $p == "" or .project == $p or any((.projects // [])[]; . == $p);
def friction_terms:
  [ [5, (.reverted_7d // 0), "reverted"],
    [2, (.prs_closed_unmerged // 0), "closed unmerged"],
    [2, (.corrections.lessons_written // 0), "lessons written"],
    [1, (.corrections.interrupts // 0), "interrupts"],
    [1, (.hard_errors.denied // 0), "denied"],
    [1, (.hard_errors.api_error // 0), "API errors"],
    [1, (.delivery.nudges // 0), "nudges"],
    [1, (.delivery.merged.ci_reds // 0), "CI reds before merge"] ];
def friction: friction_terms | map(.[0] * .[1]) | add;
def why:
  friction_terms | map(select(.[1] > 0) | (if .[0] > 1 then "\(.[0]) x " else "" end) + "\(.[1]) \(.[2])")
  | join(" + ");
EOF
}

# so_langfuse_events - stdin: outcome rows (so_latest lines). stdout: one Langfuse
# `score-create` ingestion event per (session, measure), keyed on sessionId, which is the
# same Claude session id the Alloy -> Langfuse traces carry. The score id has no
# timestamp, so a re-observed session overwrites its scores in place; the event id does,
# because Langfuse dedupes events by it. A measure the row has as null (a runner's
# corrections) is left out rather than sent as 0. These scores are a VIEW of the outcome
# rows, which stay canonical: they exist so Langfuse can filter traces by them.
so_langfuse_events() {
  jq -c "$(so_friction_def)"'
    . as $r
    | [ ["friction", friction],
        ["prs_merged", .prs_merged],
        ["prs_closed_unmerged", .prs_closed_unmerged],
        ["reverted_7d", .reverted_7d],
        ["interrupts", .corrections.interrupts],
        ["lessons_written", .corrections.lessons_written],
        ["denied", .hard_errors.denied],
        ["api_error", .hard_errors.api_error],
        ["tool_errors", .hard_errors.tool_errors],
        ["compactions", (.activity.compactions | values | .auto + .manual)],
        ["nudges", .delivery.nudges],
        ["ci_reds", .delivery.merged.ci_reds],
        ["lines_added", .delivery.merged.lines_added] ][]
    | select(.[1] != null)
    | { id: "so:\($r.session_id):\(.[0]):\($r.observed)",
        type: "score-create",
        timestamp: $r.observed,
        body: { id: "so:\($r.session_id):\(.[0])", sessionId: $r.session_id,
                name: .[0], value: .[1], dataType: "NUMERIC",
                metadata: { project: $r.project, runner: $r.runner, agent: $r.agent, final: $r.final } } }'
}

# so_langfuse_deletes - stdin: outcome rows (so_latest lines). stdout: one Langfuse
# score id per line for PR measures that are null (a pruned transcript with no queue/link PRs),
# so re-observing a pruned session clears any 0 scores pushed before null was written.
so_langfuse_deletes() {
  jq -r '
    . as $r
    | [ ["prs_merged", .prs_merged],
        ["prs_closed_unmerged", .prs_closed_unmerged],
        ["reverted_7d", .reverted_7d] ][]
    | select(.[1] == null)
    | "so:\($r.session_id):\(.[0])"'
}
