#!/usr/bin/env bash
# skill-drift lib: the drivers: run_static, entries, the doc set, the dups corpus, the freezable test.
# Functions only, sourced by .local/bin/skill-drift, which owns the globals they read and the modes
# that call them. No top-level side effect, so the sourcing order does not matter.

# run_static <contract> <root>...
#
# <contract> is `full` or `project`.
#
#   full        the Claude corpus: category/tags/reviewed, the category directory
#               layout, the description budget, the house ASCII rule, the heading.
#   project     the same minus category/tags/reviewed and the category layout, which
#               mean nothing outside dotfiles. --profile project: a game repo's flat
#               .claude/skills/<name>/ is still a Claude skill, listed like any other.
#
# Codex reads this same corpus: .config/codex/sync-codex-home.sh links each deployed
# skill into ~/.codex/skills, so there is no second corpus to lint.
run_static() {
  local contract="$1"; shift
  local root m d s parent c
  SEEN_NAME=()
  for root in "$@"; do
    [ -d "$root" ] || continue
    while IFS= read -r m; do
      [ -n "$m" ] || continue
      d="$(dirname "$m")"; s="$(basename "$d")"
      parent="$(basename "$(dirname "$d")")"
      # A flat skill sits directly under skills/, so it has no category dir.
      [ "$parent" = "skills" ] && parent=""
      if [ -n "${SEEN_NAME[$s]:-}" ]; then
        add DUPNAME "$s" "$d" "also defined at ${SEEN_NAME[$s]}"
      else
        SEEN_NAME[$s]="$d"
      fi
      check_frontmatter "$s" "$m" name description
      check_yaml        "$s" "$m"
      check_name        "$s" "$m"
      [ "$contract" = full ] && check_meta "$s" "$m" "$parent" && check_system "$s" "$m"
      check_desc_len "$s" "$m"
      check_skill_len "$s" "$m"
      check_ascii    "$s" "$m"
      check_heading  "$s" "$m"
      check_argsub   "$s" "$m"
      check_gh_watch "$s" "$m"
      check_bare_claude "$s" "$m"
      check_admit    "$s" "$m"
      check_replaces "$s" "$m"
    done < <(find_skills "$root")
  done
  # A category directory that shares a name with a skill: comms/comms/ makes
  # `git mv` refuse, and it silently swallowed two sibling skills once already.
  #
  # A directory is a CATEGORY only if it does not itself hold a SKILL.md. Without
  # that test every skill in the flat layout counts as a category colliding with
  # itself, which reported 68 findings for a corpus that had none.
  [ "$contract" = full ] || return 0
  [ -n "${SYSTEM_IDS// /}" ] || add SYSTEM registry "$SYSTEMS_DOC" "no Systems table read, so no metadata.system id was checked"
  [ -z "$MAP_BAD" ] || add SYSTEM registry "$MAP_BAD" "the project map does not parse, so no own system id was checked"
  for root in "$@"; do
    [ -d "$root" ] || continue
    for d in "$root"/*/; do
      [ -d "$d" ] || continue
      [ -f "$d/SKILL.md" ] && continue
      c="$(basename "$d")"
      [ -n "${SEEN_NAME[$c]:-}" ] && add CATCOLLIDE "$c" "$root/$c" "a category cannot share a name with a skill"
    done
  done
  return 0
}

find_commands() { [ -d "$1/.claude/commands" ] && find "$1/.claude/commands" -name '*.md' -type f | sort; }

find_agents()   { [ -d "$1/.claude/agents" ] && find "$1/.claude/agents" -maxdepth 1 -name '*.md' -type f | sort; }

# check_entry <label> <file> <required-key>...
# A file with no frontmatter stops at that finding: fm would hand its prose to the parser.
check_entry() {
  local label="$1" f="$2"
  check_frontmatter "$@"
  check_ascii "$label" "$f"
  grep -q '^---$' <<<"$(head -1 "$f")" || return 0
  check_yaml     "$label" "$f"
  check_desc_len "$label" "$f"
}

# run_entries <repo>...: commands and agents share the listing and the house rules with
# skills. A command's name is its path, so only an agent has a name: key to require.
run_entries() {
  local repo m rel
  for repo in "$@"; do
    while IFS= read -r m; do
      [ -n "$m" ] || continue
      rel="${m#"$repo/.claude/commands/"}"
      check_entry "command:${rel%.md}" "$m" description
    done < <(find_commands "$repo")
    while IFS= read -r m; do
      [ -n "$m" ] || continue
      check_entry "agent:$(basename "$m" .md)" "$m" name description
    done < <(find_agents "$repo")
  done
}

# The global doc set: what loads into, or is pointed at by, every session, plus the public
# repo's own docs/ and path-scoped .claude/rules, which no other check reads.
# Memory dirs exist once per config dir (~/.claude, ~/.claude-personal, ...) but
# resolve to one tree, so they are deduped by real path.
doc_set() {
  local anchors lessons
  anchors="$(store_dir anchors)" && lessons="$(store_dir lessons)" || return 2
  # readlink -e drops missing paths and unmatched globs; -f below drops directories.
  if [ -n "${DRIFT_DOCS:-}" ]; then printf '%s\n' "$DRIFT_DOCS"
  else printf '%s\n' "$CLAUDE_MD" "$PUB/CLAUDE.md" "$PUB/AGENTS.md" "$PRIV/AGENTS.md" \
    "$PUB"/docs/*.md "$PUB"/docs/*/*.md "$PUB"/.claude/rules/*.md \
    "$HOME"/.local/src/docs/*.md "$AGENTCTL_DIR"/*.md \
    "$anchors"/*.md "$lessons"/*.md \
    "$HOME"/.claude*/projects/*/memory/*.md
  fi | xargs -d '\n' -r readlink -e -- | sort -u | while IFS= read -r f; do [ -f "$f" ] && printf '%s\n' "$f"; done
}

# --- --overrides: the skill-usage toggle --------------------------------------
#
# A route (another skill, a global doc or a runner conf naming the skill) is how a reader gets to it, so
# whether a routed skill is listed stays the human's call: the count never hides one. The name
# matches whole (no letter, digit, - or _ beside it). A one-word name like scope matches prose
# too, which errs on the side that leaves a skill alone. One grep with no pipe: under pipefail,
# grep -l | grep -q lost the SIGPIPE race on a name many files carry and read the match as a miss
# (release was hidden on #5968).
routed() {
  local own="$SKILLS/$1/SKILL.md" f docs=()
  for f in "${ROUTE_DOCS[@]}"; do [ "$f" = "$own" ] || docs+=("$f"); done
  [ ${#docs[@]} -gt 0 ] && grep -qE "(^|[^[:alnum:]_-])$1([^[:alnum:]_-]|$)" "${docs[@]}" 2>/dev/null
}

# --- dups: the same instruction written in two homes ---------------------------
#
# The corpus is doc_set plus the skills, roles and prompts that also carry rules. A pair is
# two lines in different files, so a file restating itself never counts. Kinds, globs and
# ranks come from instruction-homes.json in the agentctl conf (private repo); the global file
# is whatever $CLAUDE_MD resolves to, as everywhere else in this script.
dup_corpus() {
  local conf="$AGENTCTL_DIR"
  { doc_set
    { find -L "$SKILLS" -maxdepth 3 -name SKILL.md
      find -L "$conf/roles" -maxdepth 1 -name '*.role'
      find -L "$conf/prompts" -maxdepth 1 -name '*.md'
    } 2>/dev/null | xargs -d '\n' -r readlink -e --
  } | sort -u
}

# When FILE sits in a linked git worktree of a non-bare repo: the main checkout's root, then
# FILE's path there (which may not exist yet), one a line; else nothing. The corpus is the
# stowed main checkout, so --file on a worktree path matched no corpus file and reported
# 0 pairs: the edit-time guard never fired for an agent's edit (ar-6519).
dup_twin() {
  local dir="${1%/*}" top common main
  top=$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null) || return 0
  common=$(git -C "$dir" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 0
  [ "$(git -C "$dir" rev-parse --path-format=absolute --git-dir 2>/dev/null)" = "$common" ] && return 0
  [ "${common##*/}" = .git ] || return 0
  main=$(readlink -m -- "${common%/.git}")
  printf '%s\n%s\n' "$main" "$(readlink -m -- "$main/${1#"$top"/}")"
}

# --- lint (what CI runs) ------------------------------------------------------
#
# The baseline holds `TYPE|subject` lines. Only debt that predates its rule may sit there:
# NONASCII, NOHEADING, and anything on a command or agent, linted only since 2026-11.
# Every other check was clean when it landed, so it stays a hard error from the first run.
freezable() {
  case "$1|$2" in
    NONASCII\|*|NOHEADING\|*|*\|command:*|*\|agent:*) return 0 ;;
    *) return 1 ;;
  esac
}
# Rust or bash: Bash: text checks over skill docs | carried by: stays | system: notes
