#!/bin/bash
# Session preflight hook — injects plan/lesson/git context at session start.
# Emits stdout JSON with hookSpecificOutput.additionalContext so the AI sees
# plans/lessons/git on turn 1. Non-blocking.

set -euo pipefail

PROJECT_DIR="${CLAUDE_PROJECT_DIR:-$PWD}"
. "$(dirname "$0")/project-name.sh"
# The ~/.agent stores resolve through agent-store.sh, guarded as the libs below are: without it,
# said on stderr, no plan, lesson, anchor or hold is read.
AGENT_STORE_LIB="${AGENT_STORE_LIB:-$(dirname "$(realpath "$0")")/../../.local/lib/agent-store.sh}"
# shellcheck source=../../.local/lib/agent-store.sh
. "$AGENT_STORE_LIB" 2>/dev/null || { echo "session-preflight: no $AGENT_STORE_LIB, so no store is read" >&2; store_dir() { return 2; }; }
# store <name> -> its path, or one that does not exist when it cannot be resolved, so a read finds
# nothing instead of ending the preflight under set -e
store() { store_dir "$1" || echo "/nonexistent/agent-store/$1"; }

# The hook payload, read only when piped, so a manual TTY run does not block on a read.
PAYLOAD=""
[ -t 0 ] || PAYLOAD=$(cat 2>/dev/null || true)
# One jq call: a later prompt, which adds nothing, pays only this and the .done check. With no jq
# a prompt's payload cannot be read, and falling through would re-send the whole turn 1.
HOOK_EVENT="" EVENT_SID=""
if [ -n "$PAYLOAD" ] && command -v jq >/dev/null 2>&1; then
  read -r HOOK_EVENT EVENT_SID < <(jq -r '"\(.hook_event_name // "-") \(.session_id // "")"' <<<"$PAYLOAD" 2>/dev/null) || true
elif [[ "$PAYLOAD" == *UserPromptSubmit* ]]; then
  exit 0
fi

# One size budget, here and nowhere else. Past Claude Code's ~10 KB hook-output cap the
# whole preflight is saved to a file and the model gets a 2 KB preview, which on
# 2026-11-02 was the anchor header and one decisions entry: board, focus, lessons,
# plans, commits and PRs never arrived. So sections go in priority order, and the first
# one that would take the total past the budget is left out with everything after it,
# named on a final line with where to read it. The reserve keeps that line inside the
# budget too. The first prompt's lessons, plans and hub pages keep to it as well. Bytes,
# not characters: the emoji are 4 bytes each.
PREFLIGHT_BUDGET=9000
PREFLIGHT_RESERVE=400
bytes() { local LC_ALL=C; printf '%s' "${#1}"; }

# Lessons and plans for the first prompt. SessionStart sees only the cwd, branch and queue title, so a hand
# session on main got lessons matched to none of its work; the first prompt says what the work is.
# On the first UserPromptSubmit of a session only: the top 3 of `lessons pick --matched` against
# the prompt, less the lines turn 1 already carried, logged as delivered. A later prompt, or one
# nothing matches, adds nothing. State is per session under $XDG_RUNTIME_DIR (tmpfs, gone at
# reboot): <sid> holds turn 1's lessons until the first prompt reads it, <sid>.done marks that
# the first prompt was seen, so a resume or compaction after it records nothing, and <sid>.retry
# marks that a dispatched session's item lookup already missed once.
SHOWN_DIR="${XDG_RUNTIME_DIR:+$XDG_RUNTIME_DIR/lessons-shown}"
valid_sid() { [ -n "$1" ] && [ "${1//[^A-Za-z0-9_-]/}" = "$1" ]; }
# A queue item's title from its `agent-queue show --json`, less the "<plan> P<n>: " prefix.
item_title() { jq -r '.title // empty' <<<"$1" 2>/dev/null | sed -E 's/^[a-z0-9-]+ P[0-9]+: //' || true; }
# Hub pages for the first prompt: the compiled knowledge pages (`kblab knowledge`) the work matches, so a
# session learns one exists and opens it on demand (3 of 1,522 sessions opened one in a week, the plan's
# count). Tuning: knowledge-hint.conf beside this hook; without it, no hint. P5 of the plan that file
# names keeps or deletes this on the hub-opens KPI; the line's prefix marks the sessions shown one.
KNOWLEDGE_HINT_CONF="${KNOWLEDGE_HINT_CONF:-$(dirname "$0")/knowledge-hint.conf}"
# knowledge_hint <query> <project> -> one "Hub page for this work:" line per page the query's first
# QUERY_WORDS distinct words score above MIN_SCORE, at most MAX_PAGES, each with its summary. Only
# core/ pages and the project's own (projects/<project>/) count: health, finance, other projects' and
# reference pages never show. A failed or slow kblab call prints nothing and says so on stderr.
knowledge_hint() {
  local query k v min="" words="" max="" chars="" secs="" rows names name summary list line out="" rc=0
  [ -r "$KNOWLEDGE_HINT_CONF" ] && command -v kblab >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1 || return 0
  # The last line counts with or without its newline.
  while IFS='=' read -r k v || [ -n "$k" ]; do
    case "$k" in MIN_SCORE) min=$v ;; QUERY_WORDS) words=$v ;; MAX_PAGES) max=$v ;; SUMMARY_CHARS) chars=$v ;; TIMEOUT_S) secs=$v ;; esac
  done < "$KNOWLEDGE_HINT_CONF"
  [[ "$min" =~ ^[0-9]+(\.[0-9]+)?$ && "$secs" =~ ^[0-9]+(\.[0-9]+)?$ && "$words$max$chars" =~ ^[0-9]+$ && -n "$words" && -n "$max" && -n "$chars" ]] ||
    { echo "session-preflight: $KNOWLEDGE_HINT_CONF lacks a number for one of its keys, so no hub page is named" >&2; return 0; }
  query=$(tr -s '[:space:]' '\n' <<<"$1" | awk -v n="$words" 'NF && !seen[$0]++ { printf "%s%s", (k++ ? " " : ""), $0; if (k == n) exit }')
  [ -n "$query" ] || return 0
  # 20 sections, so pages the filter below drops (other projects', subjects') cannot crowd out a core one.
  rows=$(timeout "$secs" kblab knowledge search --json -n 20 -- "$query" 2>/dev/null) || rc=$?
  # bounded: min and max are numbers the conf check above passed
  names=$(jq -r --argjson min "$min" --argjson max "$max" --arg own "projects/$2/" '
    [.[] | select(.score > $min and ((.name | startswith("core/")) or (.name | startswith($own)))) | .name]
    | reduce .[] as $n ([]; if index([$n]) then . else . + [$n] end) | .[:$max][]' <<<"$rows" 2>/dev/null) || { [ "$rc" != 0 ] || rc=1; }
  if [ "$rc" != 0 ]; then
    echo "session-preflight: kblab knowledge search failed or took over ${secs} s (exit $rc), so no hub page is named" >&2
    return 0
  fi
  while IFS= read -r name; do
    [ -n "$name" ] || continue
    # A page whose summary cannot be read is still named, without it.
    if ! list=$(timeout "$secs" kblab knowledge list "${name%/*}" --json 2>/dev/null) ||
       ! summary=$(jq -r --arg n "$name" 'first(.[] | select(.name == $n) | .summary // "") | gsub("\\s+"; " ")' <<<"$list" 2>/dev/null); then
      echo "session-preflight: kblab knowledge list ${name%/*} failed or took over ${secs} s, so $name is named without its summary" >&2
      summary=""
    fi
    # Cut at the last word end before the limit (a cut that falls on one keeps its last word).
    if [ "${#summary}" -gt "$chars" ]; then
      local cut="${summary:0:$chars}"
      [ "${summary:$chars:1}" = " " ] || [[ "$cut" != *" "* ]] || cut="${cut% *}"
      summary="${cut% }..."
    fi
    line="Hub page for this work: \`kblab knowledge show $name\`${summary:+: $summary}"
    out+="${out:+$'\n'}$line"
  done <<<"$names"
  [ -z "$out" ] || printf '%s\n' "$out"
}
first_prompt_lessons() {
  local sid="$EVENT_SID" prompt project file pick query item_json="" hint on="the first prompt"
  [ -n "$SHOWN_DIR" ] || return 0
  valid_sid "$sid" && [ ! -e "$SHOWN_DIR/$sid.done" ] || return 0
  # The ranker reads the first 12 distinct words, so 2000 chars is plenty and keeps a pasted log
  # under the argument size limit. A prompt under three words ("continue", "hi") says nothing
  # about the work, so the next prompt keeps the chance.
  prompt=$(jq -r '(.prompt // "")[:2000]' <<<"$PAYLOAD" 2>/dev/null) || return 0
  [ "$(wc -w <<<"$prompt")" -ge 3 ] || return 0
  { mkdir -p "$SHOWN_DIR" && : > "$SHOWN_DIR/$sid.done"; } 2>/dev/null || return 0
  # shellcheck disable=SC2064 # sid is a plain token (valid_sid), fixed now on purpose
  trap "rm -f '$SHOWN_DIR/$sid'" EXIT
  project=$(resolve_project_name "$PROJECT_DIR")
  file="$(store lessons)/$project.md"
  # A dispatched session's lessons match its item's title, as SessionStart's do: its first prompt is
  # the brief, and the ranker reads only its first words, the boilerplate and the plan path, so every
  # lesson it matched was chance (a preflight fix got the playground-cancel, Forgejo PR and git-login
  # lessons, 2026-12-17, ar-10246). Turn 1's lessons are left out below, so this adds only what a
  # missed lookup at startup cost.
  query="$prompt"
  if [ -n "${AGENT_QUEUE_ITEM:-}" ] && command -v agent-queue >/dev/null 2>&1; then
    on="its queue item's title"
    item_json=$(AGENT_QUEUE_LOCK_WAIT=1 agent-queue show "$AGENT_QUEUE_ITEM" --json 2>/dev/null || true)
    query=$(item_title "$item_json")
    # A missed lookup (the queue lock is busy) leaves this prompt unspent, so the next one tries
    # once more; an item that never resolves (reaped, no title) then gets none, not the brief's.
    if [ -z "$query" ]; then
      [ ! -e "$SHOWN_DIR/$sid.retry" ] || return 0
      : > "$SHOWN_DIR/$sid.retry"
      trap - EXIT
      rm -f "$SHOWN_DIR/$sid.done"
      return 0
    fi
  fi
  pick=""
  ! command -v lessons >/dev/null 2>&1 || pick=$(lessons pick -n 3 --matched "$file" "$query" 2>/dev/null || true)
  # `lessons log` counts the lines after the header, so the header says how many are left.
  pick=$(awk -v sf="$SHOWN_DIR/$sid" -v on="$on" 'BEGIN { while ((getline l < sf) > 0) seen[l] = 1 }
    NR == 1 { next }
    !($0 in seen) { body = body $0 "\n"; k++ }
    END { if (k) printf "## Lessons for this work (%d matched on %s)\n%s", k, on, body }' <<<"$pick")
  [ -z "$pick" ] || printf '%s\n' "$pick" | lessons log "$project" "$file" 2>/dev/null || true
  # The plans whose titles match the prompt, from any project: a status question ("did we finish
  # the board cleanup") is answered from the plans that did the work, and the session never looked
  # for them (2026-11-28). Recent ones only: the cache read is about 0.3 s, paid on this prompt alone.
  # Not for a dispatched session: its first prompt is the brief, which names its own plan, and the
  # ranker reads only its first words, the boilerplate and the plan path, so every match is chance
  # (three unrelated plans per brief, even at --min-terms 3, 2026-12-17, ar-10201).
  local plans=""
  [ -z "${AGENT_QUEUE_ITEM:-}" ] && command -v sessions >/dev/null 2>&1 &&
    plans=$(sessions plans --brief --days 14 -n 3 "$prompt" 2>/dev/null || true)
  [ -z "$plans" ] ||
    plans="## Plans whose titles match the first prompt (a question about past work: run \`sessions plans <topic>\` and read the Phases and Results first)"$'\n'"$plans"
  pick="$pick${pick:+${plans:+$'\n'}}$plans"
  # Not for a canary: the context ablation's full condition (fleet-bench canary ablate) scores runs
  # against the context its first ones had, and the hub pages were not in it (ar-11588).
  if [ "$(jq -r '.from // empty' <<<"$item_json" 2>/dev/null)" != canary ]; then
    hint=$(knowledge_hint "$query" "$project")
    if [ -n "$hint" ] && [ $(( $(bytes "$pick") + $(bytes "$hint") + 1 + PREFLIGHT_RESERVE )) -le "$PREFLIGHT_BUDGET" ]; then
      pick="$pick${pick:+$'\n'}$hint"
    elif [ -n "$hint" ]; then
      echo "session-preflight: the first prompt's lessons and plans leave no room in the ${PREFLIGHT_BUDGET} B budget, so no hub page is named" >&2
    fi
  fi
  [ -n "$pick" ] || return 0
  jq -nc --arg c "$pick" '{hookSpecificOutput: {hookEventName: "UserPromptSubmit", additionalContext: $c}}'
}
if [ "$HOOK_EVENT" = UserPromptSubmit ]; then
  first_prompt_lessons
  exit 0
fi
# Guarded on purpose. These hooks are deployed by `stow --no-folding .`, one symlink per
# file, so a checkout can reach a commit that adds a lib before stow has linked it. Under
# `set -e` an unguarded source of a missing file kills the whole preflight: you lose the
# anchor, plans, lessons and git context at turn 1, and the only symptom is silence.
# The anchor renderer. Losing it degrades the anchor to
# its full untrimmed self (bigger, still correct); an unguarded source would lose the turn.
ANCHOR_LIB="$(dirname "$0")/anchor-lib.sh"
if [ -r "$ANCHOR_LIB" ]; then
  # shellcheck source=/dev/null
  . "$ANCHOR_LIB"
fi
PROJECT_NAME=$(resolve_project_name "$PROJECT_DIR")
LESSONS_STORE="$(store lessons)"
PLAN_DIR="$(store plans)/$PROJECT_NAME"
LESSONS_FILE="$LESSONS_STORE/${PROJECT_NAME}.md"
ANCHOR_FILE="$(store anchors)/${PROJECT_NAME}.md"
# Compaction marker — canonical path is defined in compact-prep.sh (kept in sync here).
# Read on a `source == compact` SessionStart to surface a "just compacted" banner.
COMPACT_MARKER="$(store compact)/${PROJECT_NAME}.pending"

# An APP inside a repo (a tracker entry with `repo` + `path`) is part of that repo. Two
# things follow: the repo's lessons/plans still apply to it, and its git rows must be
# scoped to the app's own subtree or they show all 12 apps. The parent is the `repo`.
PROJECT_MAP="$(project_map_file)"
PARENT_NAME=""; PROJECT_PATHFILTER=""
if [ -f "$PROJECT_MAP" ] && command -v jq >/dev/null 2>&1; then
  PARENT_NAME=$(jq -r --arg n "$PROJECT_NAME" '.trackers[$n] | objects | select(.path) | .repo // empty' "$PROJECT_MAP" 2>/dev/null || true)
  PROJECT_PATHFILTER=$(jq -r --arg n "$PROJECT_NAME" '.trackers[$n].path // empty' "$PROJECT_MAP" 2>/dev/null || true)
fi

# The SessionStart payload's `source`: startup|resume|compact|clear|fork.
HOOK_SOURCE="" HOOK_SID=""
if [ -n "$PAYLOAD" ] && command -v jq >/dev/null 2>&1; then
  read -r HOOK_SOURCE HOOK_SID < <(jq -r '"\(.source // "-") \(.session_id // "")"' <<<"$PAYLOAD" 2>/dev/null) || true
  [ "$HOOK_SOURCE" != - ] || HOOK_SOURCE=""
fi
# The session's own cargo runs get this host's build job count (build_jobs in build-scope.sh), written to
# the file Claude Code sources before each Bash command; a count already set wins, and with no count the
# session starts all the same. Why: at cargo's default, a job for every CPU, the overlapping builds of
# about 9 sessions paged NodeLoadHigh on razer-laptop (2026-12-21, ar-11107).
BUILD_SCOPE_LIB="${BUILD_SCOPE_LIB:-$(dirname "$(realpath "$0")")/../../.local/lib/build-scope.sh}"
if [ -n "${CLAUDE_ENV_FILE:-}" ] && [ -z "${CARGO_BUILD_JOBS:-}" ] && ! grep -qs '^export CARGO_BUILD_JOBS=' "$CLAUDE_ENV_FILE"; then
  # shellcheck source=../../.local/lib/build-scope.sh
  if jobs=$(. "$BUILD_SCOPE_LIB" 2>/dev/null && build_jobs) && [ -n "$jobs" ]; then
    echo "export CARGO_BUILD_JOBS=$jobs" >>"$CLAUDE_ENV_FILE" || true
  else
    echo "session-preflight: no build job count from $BUILD_SCOPE_LIB, so cargo runs at its default here" >&2
  fi
fi
# A /clear or a fork starts a new session id, so it needs the count above and nothing more.
case $HOOK_SOURCE in clear | fork) exit 0 ;; esac
# Preserve the first snapshot across resume and compaction.
if [ -n "$HOOK_SID" ]; then
  python3 "$(dirname "$0")/stop-session-changes.py" start "$PROJECT_DIR" "$HOOK_SID" 2>/dev/null || true
fi

# The fleet state document, for a hold's setter below and the open-session count further down:
# one staleness rule, FLEET_STALE from `agent-core state stale-secs`. Guarded as the libs above:
# without agent-core, said on stderr, neither is shown.
PREFLIGHT_AGENT_CORE="${PREFLIGHT_AGENT_CORE:-$(dirname "$(realpath "$0")")/../../.local/bin/agent-core}"
FLEET_STATE="" FLEET_STALE=""
if ! FLEET_STATE="$("$PREFLIGHT_AGENT_CORE" state file 2>/dev/null)"; then
  FLEET_STATE=""
  echo "session-preflight: no $PREFLIGHT_AGENT_CORE, so open sessions and a hold's live setter are not shown" >&2
elif [ -f "$FLEET_STATE" ] && command -v jq >/dev/null 2>&1; then
  # -1 (and why, on stderr) when state.conf has no number: shown as no document
  FLEET_STALE="$("$PREFLIGHT_AGENT_CORE" state stale-secs)"
  [ "$FLEET_STALE" -ge 0 ] 2>/dev/null || FLEET_STALE=""
fi

# hold_setter_live <by> -> " (setter live: <target>, message it ...)" when a hold's by: name is a
# live Claude session on this host, else nothing. A by: is a tmux target (hub/dotfiles:1, or
# dotfiles:1 without the server), a Claude session id or a label (coordinator). Rows are read as
# the open-session count reads them: a finished bucket or PARKED is gone, a row with a host is
# another machine's, and this session is not its own setter. A document older than
# FLEET_STALE or a missing one says nothing, so a stale row never claims a live setter.
hold_setter_live() {
  local by="$1" live
  { [ -n "$by" ] && [ "$by" != human ] && [ -n "$FLEET_STALE" ]; } || return 0
  # bounded: an epoch second, a count and one name
  live="$(jq -r --arg by "$by" --arg me "${HOOK_SID:-}" --argjson now "$(date +%s)" --argjson age "$FLEET_STALE" '
    select($now - (.generated_epoch // 0) <= $age)
    | ((.vocab.finished // []) + ["PARKED"]) as $gone
    | [.sessions[]? | select((.harness // "claude") == "claude" and .host == null
                             and (.session_id // "") != $me and (.target | type) == "string"
                             and ((.bucket // "") as $b | $gone | index($b) | not))
        | select(.session_id == $by or .target == $by or (.target | sub("^[^/]*/"; "")) == $by
                 or ((.labels // []) | index($by)))
        | .target] | .[0:3] | join(", ")' "$FLEET_STATE" 2>/dev/null || true)"
  [ -z "$live" ] || printf ' (setter live: %s - message it with SendMessage; ListAgents shows its name)' "$live"
}

HEADER=$(
  echo "=== Session Preflight: $PROJECT_NAME ==="

  # Active fleet holds (agent-hold), first because they say what NOT to start. The
  # coordinator's messages only reach sessions already running; this is how one started
  # mid-hold finds out. Read directly so a missing agent-hold binary cannot hide a hold.
  # Only the holds that bind this session: a load hold (fleet pacing; it binds every session), a
  # hold whose resource or reason names this project, its repo or its lab projects, and a
  # resource hold that names no registered project (a workflow pause like dispatch). A hold that
  # names another registered project, and a claim, are one count line; `agent-hold list` is the
  # full view. Holds carry no project field, so the name match is the scope.
  HOLD_DIR="${AGENT_HOLD_DIR:-$(store holds)}"
  if compgen -G "$HOLD_DIR/*" >/dev/null 2>&1; then
    HOLD_NAMES=("$PROJECT_NAME")
    [ -z "$PARENT_NAME" ] || HOLD_NAMES+=("$PARENT_NAME")
    if declare -F project_lab_names >/dev/null 2>&1; then
      while IFS= read -r lab_name; do [ -n "$lab_name" ] && HOLD_NAMES+=("$lab_name"); done \
        < <(project_lab_names "$PROJECT_NAME" 2>/dev/null || true)
    fi
    HOLD_ALL=()
    if declare -F project_map_file >/dev/null 2>&1 && command -v jq >/dev/null 2>&1; then
      while IFS= read -r known; do [ -n "$known" ] && HOLD_ALL+=("$known"); done \
        < <(jq -r '(.trackers // {} | to_entries[] | select(.value | type == "object") | .key), (.paths // {} | .[] | strings)' \
          "$(project_map_file)" 2>/dev/null || true)
    fi
    HOLD_SHOWN=() HOLD_OTHER=0
    for hold in "$HOLD_DIR"/*; do
      [ -f "$hold" ] || continue
      # A hold past its until is over, as agent-hold's expired reads it (an until no date reads too).
      until_t="$(sed -n 's/^until: //p' "$hold")"
      if [ -n "$until_t" ]; then
        until_s=$(date -d "$until_t" +%s 2>/dev/null) || continue
        [ "$until_s" -gt "$(date +%s)" ] || continue
      fi
      res="${hold##*/}"
      # The default kind mirrors agent-hold's default_kind: resource for dispatch, else load.
      kind="$(sed -n 's/^kind: //p' "$hold")"
      [ -n "$kind" ] || { [ "$res" = dispatch ] && kind=resource || kind=load; }
      reason="$(sed -n 's/^reason: //p' "$hold")"
      names_ours=0 names_other=0
      for hn in "${HOLD_NAMES[@]}"; do
        [ "${#hn}" -ge 4 ] || continue
        grep -qiwF -- "$hn" <<<"$res $reason" && names_ours=1
      done
      for hn in "${HOLD_ALL[@]}"; do
        [ "${#hn}" -ge 4 ] || continue
        grep -qiwF -- "$hn" <<<"$res $reason" && names_other=1
      done
      bind=0
      if [ "$kind" = load ] || [ "$names_ours" -eq 1 ]; then bind=1
      elif [ "$kind" != claim ] && [ "$names_other" -eq 0 ]; then bind=1; fi
      if [ "$bind" -eq 1 ]; then
        # One line: a long reason is cut at the last sentence end within its first 300 chars
        # (one at least 40 chars in), else at a word.
        if [ "${#reason}" -gt 200 ]; then
          head300="${reason:0:300}"; pre="${head300%. *}"
          if [ "$pre" != "$head300" ] && [ "${#pre}" -ge 39 ]; then reason="$pre."
          else reason="${reason:0:297}"; reason="${reason% *}..."; fi
        fi
        # Its age beside the stamp, in hours under a day, so a hold that has stood for days reads
        # as old at a glance (ar-4645); a since no date reads, or one ahead of this clock, shows none.
        since="$(sed -n 's/^since: //p' "$hold")" age=""
        if [ -n "$since" ] && held_s=$(date -d "$since" +%s 2>/dev/null); then
          held_s=$(( $(date +%s) - held_s ))
          if [ "$held_s" -lt 0 ]; then age=""
          elif [ "$held_s" -ge 86400 ]; then age=" (held $((held_s / 86400))d)"; else age=" (held $((held_s / 3600))h)"; fi
        fi
        # Its grants, as `agent-hold list` shows them: a session, row, epic or plan named there
        # may run while the hold stays (a human's narrowing is a grant, not reason text).
        granted="$(sed -n 's/^granted: //p' "$hold")"
        by="$(sed -n 's/^by: //p' "$hold")"
        HOLD_SHOWN+=("$(printf '  %s since %s%s by %s: %s%s%s' "$res" "$since" "$age" \
          "$by" "$reason" "${granted:+ (granted: $granted)}" "$(hold_setter_live "$by")")")
      else
        HOLD_OTHER=$((HOLD_OTHER + 1))
      fi
    done
    if [ "${#HOLD_SHOWN[@]}" -gt 0 ]; then
      # A session the human opened (attended, no queue item: a dispatched one reads ATTENDED=1 too)
      # works on the human's own word, so a hold is a warning there; the gate that stops work is
      # dispatch's, which a hold's grants narrow. Everyone else is under it from turn 1.
      if [ "${CLAUDE_CODE_SESSION_ATTENDED:-0}" = 1 ] && [ -z "${AGENT_QUEUE_ITEM:-}" ]; then
        echo "Active holds (a warning: the human opened this session; if the work asked is what a hold stops, ask before starting it):"
      else
        echo "STOP: Active holds - do not start work on these until released (GO):"
      fi
      printf '%s\n' "${HOLD_SHOWN[@]}"
    fi
    if [ "$HOLD_OTHER" -gt 0 ]; then
      echo "  +$HOLD_OTHER hold(s) for other projects or claims - \`agent-hold list\`; how to honor one: the fleet-comms skill"
    fi
    echo
  fi

  # A signed-out gh, before anything sends a session to work around it (ar-2876): signing gh back
  # in is the human's, and gh-login-guard.py denies a session's own `gh auth login`. A file read,
  # no network: `gh auth logout` and a deleted hosts.yml both drop the github.com entry. Only where
  # gh was set up (its config dir exists), so a host that never used gh is not told to ask.
  GH_DIR="${GH_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/gh}"
  GH_HOSTS="$GH_DIR/hosts.yml"
  if [ -z "${GH_TOKEN:-}${GITHUB_TOKEN:-}" ] && [ -d "$GH_DIR" ] && command -v gh >/dev/null 2>&1 &&
     ! grep -qs '^github\.com:' "$GH_HOSTS"; then
    GH_HOST_NAME="$(uname -n 2>/dev/null || true)"
    echo "gh is signed out on ${GH_HOST_NAME:-this host} (no github.com login in $GH_HOSTS). Only the human signs it back in (\`gh auth login\`): do not rebuild the login yourself (no \`gh auth login --with-token\` from rbw or SOPS, no hosts.yml copied from another host, no PAT). Work that needs gh waits on one shared ask, \`agent-ask post --blocker ${GH_HOST_NAME:-host}/gh:auth ...\`; carry on with the rest."
    echo
  fi

  # Post-compaction banner — after auto/manual compaction Claude Code fires a fresh
  # SessionStart with source=compact. The raw conversation was just summarized, so
  # re-surface the durable pointers (below) and flag that uncaptured in-flight work
  # may have been dropped. The PreCompact hook (compact-prep.sh) archived the full
  # transcript and left a marker; point at it. The marker is left in place for the
  # /compact-prep reconcile run to clear — it owns the pointer to the archive.
  if [ "$HOOK_SOURCE" = "compact" ]; then
    echo "🗜  Context was just compacted."
    if [ -f "$COMPACT_MARKER" ]; then
      c_reason=$(awk -F= '/^reason=/{print $2; exit}' "$COMPACT_MARKER" 2>/dev/null)
      # The transcript itself, not a copy of it: compaction grows the session JSONL in
      # place rather than rotating it, so the pre-compaction turns are still in this file.
      c_arch=$(awk -F= '/^transcript=/{print $2; exit}' "$COMPACT_MARKER" 2>/dev/null)
      echo "   Trigger: ${c_reason:-unknown}. Durable-layer pointers are re-injected below."
      echo "   In-flight work not written to the durable layer may have been summarized away."
      echo "   Run /compact-prep check to reconcile${c_arch:+ against the full transcript:}"
      [ -n "$c_arch" ] && echo "     $c_arch"
    else
      echo "   Durable-layer pointers re-injected below. Run /compact-prep check if unsure nothing was lost."
    fi
    echo
  fi
)

# Everything below HEADER is a SECTION, built into its own variable and then assembled
# in priority order under one byte budget (see the end of the file). Each one keeps the
# trailing blank line it prints; command substitution strips it and the assembly puts
# it back.

# Key facts: the anchor (the project's front door) minus its decisions log, which
# anchor_inject replaces with one pointer line, and minus the generated plans section,
# which the preflight places itself further down the priority order. Falls back to plain
# `cat` when the lib is not stowed yet; the budget then decides whether that fits.
SEC_FACTS=""
if [ -f "$ANCHOR_FILE" ]; then
  SEC_FACTS=$(
    echo "=== Anchor: $PROJECT_NAME (project index) ==="
    if declare -F anchor_inject >/dev/null 2>&1; then
      anchor_inject "$ANCHOR_FILE" '^(Active plans( [(]|$)|Lab$|Links$)'
    else
      cat "$ANCHOR_FILE"
    fi
    echo "=== end anchor ==="
  )
fi

# No board block: the backlog is `notes board`, a session never needs a pile of other rows at turn 1,
# and the ones it printed were other projects' (the dotfiles repo joins to two lab projects).
# A dispatched session gets its own queue item's row, read below with the lessons' work text.

# One count line for the other sessions still open on this project, read from the fleet state
# file that `fleet-sessions --write` keeps (one writer; this only reads it). A new session
# should know it is not alone (2026-11-19: the Pi power session was open and mid-answer), but a
# list of up to 8 topics was paid on every start; `fleet-sessions` has the list. The project is
# the one a row carries (resolve_project_name of its cwd, the same call as PROJECT_NAME), so a
# sibling worktree (`dotfiles-agent-7`) counts, not only this checkout (ar-3879); a session in
# this checkout or below it counts too, for an app whose name differs from its repo's. Only this
# host's sessions; the document's own `vocab` says which buckets are finished, and PARKED is left
# out too, as its claude is gone. A state file older than FLEET_STALE shows nothing,
# since a stopped writer would count sessions long closed. The project is the cwd's (a monorepo
# root resolves by branch, so a sibling on another app's branch is missed: a count, not a lock),
# and the reserved `_unscoped` matches by checkout only, since its sessions are unrelated. No
# session id (a manual run): no line, since the session could not leave itself out.
# Guarded as the libs above: no FLEET_STALE (no agent-core, document or jq) skips this block.
SEC_OPEN=""
if [ -n "$HOOK_SID" ] && [ -n "$FLEET_STALE" ]; then
  # bounded: an epoch second or a count
  SEC_OPEN=$(jq -r --arg cwd "$(realpath "$PROJECT_DIR" 2>/dev/null || printf '%s' "$PROJECT_DIR")" \
    --arg proj "$([ "$PROJECT_NAME" = _unscoped ] || printf '%s' "$PROJECT_NAME")" --arg me "$HOOK_SID" --argjson now "$(date +%s)" --argjson age "$FLEET_STALE" '
    select($now - (.generated_epoch // 0) <= $age)
    | ((.vocab.finished // []) + ["PARKED"]) as $gone
    | [.sessions[]? | select((.session_id | type) == "string" and .session_id != $me
                             and .host == null
                             and ((.bucket // "") as $b | $gone | index($b) | not))
                    | {here: ((.cwd // "") | . == $cwd or startswith($cwd + "/")), proj: ($proj != "" and .project == $proj)}
                    | select(.here or .proj)] as $open
    | select(($open | length) > 0)
    | ($open | map(select(.here)) | length) as $n
    | if $proj == "" then "\($open | length) other session(s) open in this checkout"
      else "\($open | length) other session(s) open on \($proj)\(if $n > 0 then " (\($n) in this checkout)" else "" end)" end
      + " - `fleet-sessions` lists them."
    ' "$FLEET_STATE" 2>/dev/null) || SEC_OPEN=""
fi

# No Focus block: today's `## Focus` is the human's list, and every session paid about
# 850 chars of turn 1 (629 of 630 sessions, 2026-11-05) to be told it was not theirs.
# Where an agent's own task goes is CLAUDE.md's rule ("Track your work in the queue").

# Lessons by relevance: `lessons pick --matched` ranks the project's lessons against the work this
# session is on and hands out only the ones that match (a session with no match gets none: the
# newest five were unrelated to the work 68% of the time). SessionStart sees only the cwd, so the
# work is the queue item's title for a dispatched session, plus the branch and the cwd's place in
# the repo; the first prompt says more: first_prompt_lessons above adds the lessons it matches,
# less these. Plans come from the anchor's AUTO block, which stop-post.d/87-regen-anchor.sh rewrites.
# An app in a monorepo also gets its repo's lessons: CI, release plumbing and k8s still bind it.
WORK_TEXT="" SEC_TASK=""
if [ -n "${AGENT_QUEUE_ITEM:-}" ] && command -v agent-queue >/dev/null 2>&1; then
  # A 1 s wait on the queue lock (about 2 s worst case: the gate and the lock each get it),
  # not 10: `show` queues behind writers, and a dispatched start under load spent about
  # 10 s here (48 of 300 starts, 2026-11-17, ar-2756). A miss
  # leaves WORK_TEXT to the branch, and the first prompt adds the lessons the title matches.
  ITEM_JSON=$(AGENT_QUEUE_LOCK_WAIT=1 agent-queue show "$AGENT_QUEUE_ITEM" --json 2>/dev/null || true)
  ITEM_TITLE=$(item_title "$ITEM_JSON")
  # The item's own row, and only that one: its slug, its board row, its title.
  if [ -n "$ITEM_TITLE" ]; then
    ITEM_ROW=$(jq -r '.row // empty' <<<"$ITEM_JSON" 2>/dev/null || true)
    SEC_TASK="Your queue item: $AGENT_QUEUE_ITEM${ITEM_ROW:+ (board row $ITEM_ROW)}: $ITEM_TITLE"
    # Its comments (agent-queue comment), the last five: a hand resume or a compaction reads them here, where
    # the dispatch brief's own copy (brief.rs) is gone from the context.
    ITEM_COMMENTS=$(jq -r '[(.comments // [])[]] | .[-5:] | .[] | "  \(.at) \(.by): \(.text)"' <<<"$ITEM_JSON" 2>/dev/null || true)
    [ -z "$ITEM_COMMENTS" ] || SEC_TASK+=$'\n'"Comments on it, oldest first (no cutoff here: one you already acted on may be listed; the newest wins); a human comment is a direction to follow:"$'\n'"$ITEM_COMMENTS"
  fi
  WORK_TEXT="$ITEM_TITLE"
fi
WORK_BRANCH=$(git -C "$PROJECT_DIR" branch --show-current 2>/dev/null || true)
case "$WORK_BRANCH" in main|master|develop|agent-[0-9]*) WORK_BRANCH="" ;; esac
WORK_TEXT+=" $WORK_BRANCH $(git -C "$PROJECT_DIR" rev-parse --show-prefix 2>/dev/null || true)"
PARENT_LESSONS="$LESSONS_STORE/${PARENT_NAME}.md"
[ -n "$PARENT_NAME" ] && [ -f "$PARENT_LESSONS" ] || PARENT_LESSONS=""
PICK="" PARENT_PICK=""
if command -v lessons >/dev/null 2>&1; then
  PICK=$(lessons pick --matched "$LESSONS_FILE" "$WORK_TEXT" 2>/dev/null || true)
  [ -z "$PARENT_LESSONS" ] || PARENT_PICK=$(lessons pick --matched "$PARENT_LESSONS" "$WORK_TEXT" 2>/dev/null || true)
fi
SEC_LESSONS="$PICK" PARENT_BODY="${PARENT_PICK#*$'\n'}"
[ -z "$PARENT_PICK" ] ||
  SEC_LESSONS+="${PICK:+$'\n'}Parent (repo-wide) lessons from $PARENT_LESSONS:"$'\n'"  ${PARENT_BODY//$'\n'/$'\n'  }"
SEC_PLANS=$(declare -F anchor_section >/dev/null 2>&1 && anchor_section "$ANCHOR_FILE" '^Active plans' || true)

# Commits only for one app of a monorepo, scoped to its subtree. Claude Code's own
# gitStatus already lists the repo's last 5 commits in every session that ran this
# preflight (330 of 330, 2026-11-05), so an unscoped copy is the same text twice.
# No PR list: `gh pr list` was 430 ms of a 500 ms hook on every start (2026-11-06), and five
# rows of a repo merging a hundred PRs a day cannot say whether a task is already in flight.
SEC_COMMITS=""
if [ -n "$PROJECT_PATHFILTER" ] && git -C "$PROJECT_DIR" rev-parse --git-dir >/dev/null 2>&1; then
  SEC_COMMITS=$(
    cd "$PROJECT_DIR"
    echo "Recent commits (last 5, $PROJECT_PATHFILTER):"
    # `:(top)` anchors the pathspec at the repo root. A bare path is resolved relative
    # to the CWD, so running from inside the app dir matched nothing at all.
    git log --oneline -5 -- ":(top)$PROJECT_PATHFILTER" 2>/dev/null | sed 's/^/  /' || true
  )
fi

# Yesterday: on the first hand startup of this project in a local day, the phases the newest
# earlier day-log record left unfinished here and the count of the project's open PRs, so a morning
# session resumes without being told. The record, not the wind-down notes (hundreds of sections a
# day, unordered). A dispatched session has its brief, a resume or compaction has its context, and a
# `claude -p` run (CLAUDE_CODE_ENTRYPOINT sdk-*) is no hand session, so it must not use the day's turn.
# "Newest earlier" skips a record with no next rows at all (a day no session was live), up to a week
# back. A row is this project's by its `project`, the session row's (resolve_project_name of its cwd,
# as here); a record written before day-log carried it has none, so it shows nothing. Once a day per
# project: a marker beside lessons-shown (tmpfs, so a reboot re-arms it), written once the check ran,
# unless the budget cut the block. No record, an unreadable one or no row: no block.
YESTERDAY_BUDGET=900
SEC_YESTERDAY="" YESTERDAY_MARK=""
if [ "$HOOK_SOURCE" = startup ] && [ -z "${AGENT_QUEUE_ITEM:-}" ] && [ -n "${XDG_RUNTIME_DIR:-}" ] &&
   [ "${CLAUDE_CODE_ENTRYPOINT:-cli}" = cli ]; then
  printf -v TODAY '%(%F)T' -1
  YESTERDAY_MARK="$XDG_RUNTIME_DIR/yesterday-shown/${PROJECT_NAME//[^A-Za-z0-9_.-]/_}.$TODAY"
  if [ -e "$YESTERDAY_MARK" ]; then
    YESTERDAY_MARK=""
  else
    # The glob sorts by date: the newest 7 records before today, newest first.
    daylogs=("$(store daylog)"/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9].json) earlier=()
    for ((i = ${#daylogs[@]} - 1; i >= 0 && ${#earlier[@]} < 7; i--)); do
      d=${daylogs[i]##*/}
      if [[ "${d%.json}" < "$TODAY" ]] && [ -f "${daylogs[i]}" ]; then earlier+=("${daylogs[i]}"); fi
    done
    # bounded: a fixed byte cap
    [ ${#earlier[@]} -eq 0 ] || SEC_YESTERDAY=$(jq -rn --arg p "$PROJECT_NAME" --argjson cap "$YESTERDAY_BUDGET" '
      def mine: objects | select(.project == $p);
      first(inputs | select([.next[]? | objects] | length > 0) | [., input_filename]) as [$r, $f]
        | ($f | split("/")[-1] | rtrimstr(".json")) as $day
        | [$r.next[] | mine | (.done // 0) as $d
           | select((.total | type) == "number" and ($d | type) == "number" and $d < .total)
           | "  \(.who // "?"): \(.phase // "" | tostring | gsub("\\s+"; " ")) (\($d)/\(.total))" | .[:162]][:5] as $rows
        | select($rows | length > 0)
        | ([$r.open[]? | mine] | length) as $n
        | ["Yesterday (day-log \($day)), unfinished on \($p):"] + $rows
          + (if $n > 0 then ["\($n) PRs open: gh pr list"] else [] end)
        | reduce .[] as $l ({s: "", full: false};
            if .full then . elif (.s + $l + "\n" | utf8bytelength) <= $cap then .s += $l + "\n" else .full = true end)
        | .s
      ' "${earlier[@]}" 2>/dev/null) || SEC_YESTERDAY=""
  fi
fi

CONTEXT="$HEADER"
OMITTED=""
add_section() { # <name> <where to read it> <body>
  [ -n "$3" ] || return 0
  if [ -z "$OMITTED" ] &&
     [ $(( $(bytes "$CONTEXT") + $(bytes "$3") + 2 + PREFLIGHT_RESERVE )) -le "$PREFLIGHT_BUDGET" ]; then
    CONTEXT+=$'\n\n'"$3"
  else
    OMITTED+="${OMITTED:+, }$1 ($2)"
  fi
}
add_section "key facts" "$ANCHOR_FILE" "$SEC_FACTS"
add_section "queue item" "agent-queue show ${AGENT_QUEUE_ITEM:-}" "$SEC_TASK"
add_section "lessons digest" "$LESSONS_FILE" "$SEC_LESSONS"
# A lesson counts as delivered only once it is in the context; the archive reads the log.
if [ -n "$SEC_LESSONS" ] && [[ ", $OMITTED" != *", lessons digest ("* ]]; then
  [ -z "$PICK" ] || printf '%s\n' "$PICK" | lessons log "$PROJECT_NAME" "$LESSONS_FILE" 2>/dev/null || true
  # What turn 1 carried, for the first prompt to leave out; nothing once that prompt is past.
  [ -z "$PICK" ] || [ -z "$SHOWN_DIR" ] || ! valid_sid "$HOOK_SID" || [ -e "$SHOWN_DIR/$HOOK_SID.done" ] ||
    { mkdir -p "$SHOWN_DIR" && printf '%s\n' "$PICK" > "$SHOWN_DIR/$HOOK_SID"; } 2>/dev/null || true
  [ -z "$PARENT_PICK" ] || printf '%s\n' "$PARENT_PICK" | lessons log "$PARENT_NAME" "$PARENT_LESSONS" 2>/dev/null || true
fi
add_section "plans" "$PLAN_DIR/" "$SEC_PLANS"
add_section "open sessions" "fleet-sessions" "$SEC_OPEN"
add_section "commits" "git log" "$SEC_COMMITS"
# Last, so the budget cuts it first; marked done unless the budget cut it.
add_section "yesterday" "day-log show --date <day>" "$SEC_YESTERDAY"
if [ -n "$YESTERDAY_MARK" ] && [[ ", $OMITTED" != *", yesterday ("* ]]; then
  { mkdir -p "${YESTERDAY_MARK%/*}" && : > "$YESTERDAY_MARK"; } 2>/dev/null || true
fi
[ -n "$OMITTED" ] && CONTEXT+=$'\n\n'"+ omitted to fit the ${PREFLIGHT_BUDGET} B turn-1 budget: $OMITTED"
CONTEXT+=$'\n'"==="

jq -n --arg ctx "$CONTEXT" '{hookSpecificOutput:{hookEventName:"SessionStart",additionalContext:$ctx}}'
# Rust or bash: Rust: joins over the session registry, its transcripts and the stores a session starts from | carried by: outbox: the session registry readers in Rust | system: sessions
