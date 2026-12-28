#!/usr/bin/env bash
# skill-drift lib: checks that read the deployed tree or the usage counts: undeployed, stale, unused, promote, bypass, replaces, registration, listing.
# Functions only, sourced by .local/bin/skill-drift, which owns the globals they read and the modes
# that call them. No top-level side effect, so the sourcing order does not matter.

# A skill dir in either repo with no link in ~/.claude/skills is documented and
# unreachable - the agent cannot invoke it however well it is described.
# Discovery is by SKILL.md at any depth, matching skill-deploy, so this keeps
# working across the flat -> <category>/<name>/ move. Globbing */ instead would
# have "found" nine categories and reported all 60 real skills as undeployed.
find_skills() {
  local root="$1"
  [ -d "$root" ] || return 0
  find "$root" -mindepth 2 -maxdepth 3 -name SKILL.md -type f 2>/dev/null | sort
}

check_undeployed() {
  local repo="$1" name="$2" m skill
  [ -d "$repo/.claude/skills" ] || return 0
  while IFS= read -r m; do
    [ -n "$m" ] || continue
    skill="$(basename "$(dirname "$m")")"
    [ -e "$SKILLS/$skill" ] || add UNDEPLOYED "$skill" "$name" "in the $name repo but not linked into ~/.claude/skills"
  done < <(find_skills "$repo/.claude/skills")
  return 0
}

# reviewed is a claim about REALITY, and reality moves. Past STALE_DAYS the claim
# is not false, it is unsupported - nobody has looked.
check_stale() {
  local skill="$1" f="$2" rev age
  rev=$(fm "$f" | sed -n 's/^  reviewed:[[:space:]]*//p' | awk 'NR==1' | tr -d ' "')
  [ -n "$rev" ] || return 0
  age=$(( ( $(date +%s) - $(date -d "$rev" +%s 2>/dev/null || echo 0) ) / 86400 ))
  [ "$age" -gt "$STALE_DAYS" ] && add STALE "$skill" "$rev" "${age}d since last verified (limit ${STALE_DAYS}d)"
  return 0
}

# load_usage [days] [bypass]: every skill with a use in the window (default USAGE_DAYS) into USED,
# as the number of sessions that used it by any of USE_KINDS. With "bypass" the same scan fills
# BYPASS (sessions with a call matching the skill's metadata.replaces) and BYPASS_COVERED (those
# of them that used the skill too), DENIED (sessions a hook refused such a call in), and PREROW
# (sessions that typed it before the row that matches it took its current form).
load_usage() {
  local s n c kinds="$USE_KINDS" json
  [ "${2:-}" = bypass ] && kinds="$kinds,bypass,denied,prerow"
  json="$("$RECALL" stats --days "${1:-$USAGE_DAYS}" --kind "$kinds" --top 0 --json 2>/dev/null)"
  # "|", not a tab: whitespace IFS would collapse an empty since into covered_from's slot.
  # shellcheck disable=SC2034  # read by the modes in the entry file
  IFS='|' read -r USAGE_SINCE USAGE_COVERED < <(jq -r '"\(.since // "")|\(.covered_from // "")"' <<<"$json" 2>/dev/null)
  while IFS=$'\t' read -r s n; do
    [ -n "$s" ] && USED[$s]=$n
  done < <(jq -r '.skill_sessions // {} | to_entries[] | select(.value > 0) | "\(.key)\t\(.value)"' <<<"$json" 2>/dev/null)
  while IFS=$'\t' read -r s n c; do
    [ -n "$s" ] && BYPASS[$s]=$n BYPASS_COVERED[$s]=$c
  done < <(jq -r '.rows[]? | select(.kind == "bypass") | "\(.key)\t\(.sessions)\t\(.covered_sessions // 0)"' <<<"$json" 2>/dev/null)
  while IFS=$'\t' read -r s n; do
    [ -n "$s" ] && DENIED[$s]=$n
  done < <(jq -r '.rows[]? | select(.kind == "denied") | "\(.key)\t\(.sessions)"' <<<"$json" 2>/dev/null)
  while IFS=$'\t' read -r s n; do
    [ -n "$s" ] && PREROW[$s]=$n
  done < <(jq -r '.rows[]? | select(.kind == "prerow") | "\(.key)\t\(.sessions)"' <<<"$json" 2>/dev/null)
  return 0
}

# usage_covered: true when every transcript root reaches back over the window the last load_usage
# read. A corpus that starts inside the window reads a skill used before then as unused. Both are
# UTC in one format, so they compare as strings.
usage_covered() {
  [ -n "$USAGE_SINCE" ] && [ -n "$USAGE_COVERED" ] && ! [[ "$USAGE_COVERED" > "$USAGE_SINCE" ]]
}

# usage_note <days> <what>: the one line saying a window is not covered, so <what> is not judged.
usage_note() {
  echo "the transcripts are covered from ${USAGE_COVERED:-nothing}, not the ${1}d window from ${USAGE_SINCE:-an unknown start}, so $2"
}

# pinned <SKILL.md>: a `paths:` or model-disabled skill has its own listing rule (unlisted until used).
pinned() { [ -f "$1" ] && fm_has "$1" '^paths:|^disable-model-invocation:[[:space:]]*true'; }

# load_nameonly: the skills SETTINGS keeps "name-only" (the toggle's), into NAMEONLY.
load_nameonly() {
  local name
  [ -f "$SETTINGS" ] || return 0
  while IFS= read -r name; do [ -n "$name" ] && NAMEONLY[$name]=1; done \
    < <(jq -r '.skillOverrides // {} | to_entries[] | select(.value == "name-only") | .key' "$SETTINGS" 2>/dev/null)
  return 0
}

# load_replaces: the deployed skills that declare metadata.replaces, into REPLACES (row count).
# hand_methods.py owns the rows; this only asks it.
load_replaces() {
  local id
  while IFS=$'\t' read -r id _; do
    [ -n "$id" ] && REPLACES[${id%#*}]=$(( ${REPLACES[${id%#*}]:-0} + 1 ))
  done < <(CLAUDE_SKILLS="$SKILLS" python3 "$HAND_METHODS" --list 2>/dev/null)
  return 0
}

# A skill that declares the hand forms it replaces, with no use and no hand-typed form in the
# window, ran, denied or typed before its row, is RETIRE: nobody does that work at all. That says more
# than UNUSED, so it replaces it. A denied form is demand the guard redirected, never a reason to retire.
# UNUSED is the listing cost, so a skill that carries no description in the listing (pinned, or
# name-only by the toggle) already had its one action and is not reported; RETIRE still is.
check_unused() {
  local skill="$1"
  # No transcripts at all, or none reaching back over the window, means we cannot tell, which is
  # not the same as unused: the report says so once (usage_note).
  [ ${#USED[@]} -gt 0 ] && usage_covered || return 0
  [ "${USED[$skill]:-0}" -gt 0 ] && return 0
  if [ -n "${REPLACES[$skill]:-}" ] && [ "${BYPASS[$skill]:-0}" -eq 0 ] && [ "${DENIED[$skill]:-0}" -eq 0 ] && [ "${PREROW[$skill]:-0}" -eq 0 ]; then
    add RETIRE "$skill" "${USAGE_DAYS}d" "no use and no hand-typed form of its work in the last ${USAGE_DAYS}d"
  elif ! pinned "$SKILLS/$skill/SKILL.md" && [ -z "${NAMEONLY[$skill]:-}" ]; then
    add UNUSED "$skill" "${USAGE_DAYS}d" "no use in the last ${USAGE_DAYS}d of transcripts"
  fi
  return 0
}

# PROMOTE: a draft (`status: draft`, so unlisted) used in more than TOGGLE_MAX sessions in
# TOGGLE_DAYS, the bar the toggle hides a listed skill at, so a promoted skill is not demoted the
# next night. It counts over TOGGLE_DAYS like the toggle, so it overwrites the usage arrays with that
# window: it runs after every check that reads the 90-day ones.
# No transcripts at all means we cannot tell, as in check_unused.
check_promote() {
  local d f s n drafts=()
  for d in "$SKILLS"/*/; do
    f="$d/SKILL.md"
    [ -e "$f" ] || continue
    fm_has "$f" '^status:[[:space:]]*draft[[:space:]]*$' && drafts+=("$(basename "$d")")
  done
  [ ${#drafts[@]} -gt 0 ] || return 0
  USED=()
  load_usage "$TOGGLE_DAYS"
  [ ${#USED[@]} -gt 0 ] || return 0
  for s in "${drafts[@]}"; do
    n="${USED[$s]:-0}"
    [ "$n" -gt "$TOGGLE_MAX" ] \
      && add PROMOTE "$s" "${TOGGLE_DAYS}d" "draft used in $n sessions in the last ${TOGGLE_DAYS}d, past the toggle's bar of $TOGGLE_MAX: list it"
  done
  return 0
}

# BYPASSED: sessions typed a form the skill's metadata.replaces names and never used the skill.
check_bypass() {
  local skill="$1" n="${BYPASS[$1]:-0}" cov="${BYPASS_COVERED[$1]:-0}"
  [ $(( n - cov )) -gt 0 ] || return 0
  add BYPASSED "$skill" "${USAGE_DAYS}d" "$(( n - cov )) of $n sessions typed a form its metadata.replaces names, without the skill"
  return 0
}

# metadata.replaces rows the guard would skip are a lint finding here, not a silent no-op there.
check_replaces() {
  local skill="$1" f="$2" line
  grep -q '^  replaces:' "$f" || return 0
  while IFS= read -r line; do
    [ -n "$line" ] && add BADMETA "$skill" replaces "${line//|//}"
  done < <(python3 "$HAND_METHODS" --check "$f" 2>&1)
  return 0
}

check_registration() {
  local skill
  [ -f "$CLAUDE_MD" ] || { add DEADPATH CLAUDE.md "${CLAUDE_MD/#$HOME/\~}" "CLAUDE.md not found"; return 0; }

  # Bulleted in CLAUDE.md but absent from disk: the agent will try to invoke it.
  #
  # The "Retired" block is excluded, because naming a dead skill there is the
  # entire point of it - it is what stops the agent reaching for a skill that
  # used to exist. Flagging those would mean the only way to satisfy the check
  # is to delete the warning, which is backwards.
  while IFS= read -r skill; do
    [ -n "$skill" ] || continue
    [ -e "$SKILLS/$skill" ] || add GHOST "$skill" CLAUDE.md "bulleted in CLAUDE.md but not on disk"
  done < <(
    awk '
      /^\*\*Retired/        { skip=1; next }
      /^\*\*/               { skip=0 }
      /^##/                 { skip=0 }
      !skip
    ' "$CLAUDE_MD" \
      | grep -oE '^- `[a-z][a-z0-9:-]*`' | sed 's/^- `//; s/`$//' | grep -v ':' | sort -u
  )
  return 0
}

# The whole listing, measured the way it arrives: one `- name: description` line per
# skill and command that is listed. Over the deployed tree because only that holds both
# repos. A `paths:` or `disable-model-invocation: true` entry costs nothing until used,
# and a skill the toggle keeps "name-only" in SETTINGS costs its name line, not its description.
check_listing() {
  local total=0 f name n
  while IFS=$'\t' read -r name f; do
    pinned "$f" && continue
    n=0
    [ -z "${NAMEONLY[$name]:-}" ] && n=$(desc_bytes "$f")
    total=$((total + ${#name} + 5 + ${n:-0}))
  done < <(
    for f in "$SKILLS"/*/SKILL.md; do
      [ -e "$f" ] && printf '%s\t%s\n' "$(basename "$(dirname "$f")")" "$f"
    done
    [ -d "$COMMANDS" ] && find -L "$COMMANDS" -name '*.md' -type f | while IFS= read -r f; do
      name="${f#"$COMMANDS"/}"; name="${name%.md}"
      printf '%s\t%s\n' "${name//\//:}" "$f"
    done
  )
  [ "$total" -gt "$LISTING_MAX" ] \
    && add LISTBUDGET listing "${total}B" "listed skills and commands are over the ${LISTING_MAX}-byte budget, so the last ones arrive as a bare name"
  return 0
}
# Rust or bash: Rust: over the 40-line limit for glue | carried by: ar-11698 | system: notes
