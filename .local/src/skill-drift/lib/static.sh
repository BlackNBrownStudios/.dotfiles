#!/usr/bin/env bash
# skill-drift lib: per-skill static checks: frontmatter, name, metadata, system, length, ASCII, heading, admit.
# Functions only, sourced by .local/bin/skill-drift, which owns the globals they read and the modes
# that call them. No top-level side effect, so the sourcing order does not matter.

add() { FINDINGS+=("$1|$2|$3|$4"); }

is_common() { case "$COMMON" in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# check_frontmatter <label> <file> <required-key>...
check_frontmatter() {
  local skill="$1" f="$2" item key; shift 2
  item="$(basename "$f")"
  grep -q '^---$' <<<"$(head -1 "$f")" || { add NOFRONTMATTER "$skill" "$item" "no YAML frontmatter"; return 0; }
  for key in "$@"; do
    fm_has "$f" "^$key:" || add NOFRONTMATTER "$skill" "$item" "frontmatter missing $key:"
  done
  return 0
}

# Frontmatter that satisfies every grep above can still be invalid YAML. The
# usual culprit is an unquoted description containing ": " (colon-space), which
# YAML reads as a nested mapping key. Claude Code then drops EVERY field: the
# name falls back to the directory, the description to the body's first line,
# and allowed-tools/model/disable-model-invocation silently stop applying.
# Nothing warns at any verbosity - which is how 19 skills sat broken while this
# lint reported them valid. Grep cannot answer "is this YAML"; only a parser can.
#
# An unavailable parser is a FINDING, not a skip. A check that quietly passes
# when it could not run is the failure mode this whole file is written against.
check_yaml() {
  local skill="$1" f="$2" item out
  item="$(basename "$f")"
  out=$(fm "$f" | python3 -c '
import sys
try:
    import yaml
except ImportError:
    print("NOPARSER"); sys.exit(0)
# fm() emits the closing --- delimiter too; left in, YAML sees a second
# document and every skill fails identically.
lines = sys.stdin.read().split("\n")
while lines and not lines[-1].strip():
    lines.pop()
if lines and lines[-1].strip() == "---":
    lines.pop()
try:
    d = yaml.safe_load("\n".join(lines))
except Exception as e:
    print(" ".join(str(e).split())[:90]); sys.exit(0)
if not isinstance(d, dict):
    print("frontmatter is not a mapping")
' 2>/dev/null) || { add BADYAML "$skill" "$item" "could not run the YAML parser"; return 0; }
  [ -n "$out" ] || return 0
  if [ "$out" = NOPARSER ]; then
    add BADYAML "$skill" "$item" "PyYAML unavailable - frontmatter left unverified"
  else
    add BADYAML "$skill" "$item" "$out"
  fi
  return 0
}

fm() { sed -n '2,/^---$/p' "$1"; }

# fm_has <file> <ere>: the frontmatter has a line matching <ere>. Never `fm | grep -q` (or grep -m1,
# or grep >/dev/null): sed writes in 4 KB chunks and grep stops at the first match, so a large
# frontmatter kills sed with SIGPIPE and pipefail turns a match into a miss (CI read
# shell-test-harness as "frontmatter missing name:", ar-4853).
fm_has() { local t; t="$(fm "$1")"; grep -qE "$2" <<<"$t"; }

# The frontmatter `name` must be kebab-case AND equal the directory name. Claude
# Code takes the command from the DIRECTORY for a personal skill and from `name`
# for a plugin skill, so a mismatch means the two disagree about what this skill
# is called - and which one wins depends on how it was installed.
check_name() {
  local skill="$1" f="$2" name
  name=$(fm "$f" | awk '!n && /^name:/ {sub(/^name:[[:space:]]*/, ""); sub(/[[:space:]]*$/, ""); print; n=1}')
  [ -n "$name" ] || return 0
  grep -qE '^[a-z][a-z0-9]*(-[a-z0-9]+)*$' <<<"$name" \
    || add BADNAME "$skill" "$name" "name is not kebab-case"
  [ "$name" = "$skill" ] \
    || add BADNAME "$skill" "$name" "frontmatter name does not match the directory"
  return 0
}

# category/tags/reviewed. `reviewed` is the one that decays: it records when the
# skill's claims were last checked against reality, which is the question git
# cannot answer.
check_meta() {
  local skill="$1" f="$2" parent="$3" cat tags rev
  cat=$(fm "$f"  | sed -n 's/^  category:[[:space:]]*//p' | awk 'NR==1' | tr -d ' ')
  tags=$(fm "$f" | sed -n 's/^  tags:[[:space:]]*//p'     | awk 'NR==1')
  rev=$(fm "$f"  | sed -n 's/^  reviewed:[[:space:]]*//p' | awk 'NR==1' | tr -d ' "')

  if [ -z "$cat" ]; then
    add BADMETA "$skill" category "missing metadata.category"
  else
    case "$CATEGORIES" in
      *" $cat "*) : ;;
      *) add BADMETA "$skill" "$cat" "category is not one of:$CATEGORIES" ;;
    esac
    # The directory IS the category. Two places to read it means one can be wrong, and a flat
    # skill has only one of them: a category nothing on disk agrees with.
    if [ -z "$parent" ]; then
      add BADMETA "$skill" "$cat" "a skill sits in its category directory, .claude/skills/$cat/$skill/"
    elif [ "$cat" != "$parent" ]; then
      add BADMETA "$skill" "$cat" "category disagrees with the parent directory ($parent)"
    fi
  fi

  [ -n "$tags" ] || add BADMETA "$skill" tags "missing metadata.tags"
  case "$tags" in
    ""|\[*\]) : ;;
    *) add BADMETA "$skill" tags "tags must be an inline list, e.g. [a, b]" ;;
  esac

  if [ -z "$rev" ]; then
    add BADMETA "$skill" reviewed "missing metadata.reviewed"
  elif ! grep -qE '^[0-9]{4}-[0-9]{2}-[0-9]{2}$' <<<"$rev"; then
    add BADMETA "$skill" "$rev" "reviewed must be a quoted YYYY-MM-DD date"
  fi
  return 0
}

# system_raw <file>: metadata.system as written, without its trailing comment, which is YAML's,
# not the list's. --systems reads it too.
system_raw() {
  fm "$1" | sed -n 's/^  system:[[:space:]]*//p' | awk 'NR==1' | sed 's/[[:space:]]*#.*$//'
}

# metadata.system: an inline list of registry ids, or [any] alone. A red's fix item and the
# systems report find a system's skills by it, so a typo hides a skill from its system.
check_system() {
  local skill="$1" f="$2" raw id ids=() any=0
  raw=$(system_raw "$f")
  case "$raw" in
    "") if fm_has "$f" '^  system:'; then
          add SYSTEM "$skill" system "system must be an inline list, e.g. [ci, tests]"
        else
          add SYSTEM "$skill" system "missing metadata.system: the systems it works on, or [any]"
        fi
        return 0 ;;
    \[*\]) ;;
    *) add SYSTEM "$skill" system "system must be an inline list, e.g. [ci, tests]"; return 0 ;;
  esac
  raw=${raw#[}; raw=${raw%]}
  IFS=', ' read -ra ids <<< "$raw"
  [ "${#ids[@]}" -gt 0 ] || { add SYSTEM "$skill" system "metadata.system is empty: name a system, or [any]"; return 0; }
  for id in "${ids[@]}"; do
    [ "$id" = any ] && { any=1; continue; }
    [ -n "${SYSTEM_IDS// /}" ] || continue   # no registry read: reported once, by run_static
    case "$SYSTEM_IDS$OWN_IDS" in *" $id "*) continue ;; esac
    # With no project map an own id cannot be told from a typo, so only its form is checked.
    [ "$MAP_READ" = 0 ] && grep -qE '^[a-z][a-z-]*$' <<<"$id" && continue
    add SYSTEM "$skill" "$id" "not a system id (systems.md Systems, a project's own systems in project-map.json, or any)"
  done
  [ "$any" = 0 ] || [ "${#ids[@]}" -eq 1 ] || add SYSTEM "$skill" any "any stands alone: a skill every system uses names no other"
  return 0
}

# description + when_to_use are what the skill listing shows, so that is what is
# measured, and measured the way the consumer reads it: parsed YAML, so a folded
# `>-` block counts its folded value, not its indentation and line breaks. The
# old awk counter read raw lines and so over- or under-counted every block.
desc_bytes() {
  fm "$1" | python3 -c '
import sys
try:
    import yaml
except ImportError:
    sys.exit(0)
lines = sys.stdin.read().split("\n")
while lines and not lines[-1].strip():
    lines.pop()
if lines and lines[-1].strip() == "---":
    lines.pop()
try:
    d = yaml.safe_load("\n".join(lines))
except Exception:
    sys.exit(0)
if isinstance(d, dict):
    v = "".join(str(d.get(k) or "") for k in ("description", "when_to_use"))
    print(len(v.encode("utf-8")))
' 2>/dev/null
}

check_desc_len() {
  local skill="$1" f="$2" n
  n=$(desc_bytes "$f")
  # No number means the frontmatter did not parse; check_yaml already reports that.
  [ -n "$n" ] || return 0
  [ "$n" -gt "$DESC_MAX" ] \
    && add LONGDESC "$skill" "${n}B" "description over ${DESC_MAX} bytes - it spends the listing budget other skills need"
  return 0
}

check_skill_len() {
  local n; n=$(wc -l <"$2")
  [ "$n" -le "$SKILL_MAX" ] || add LONGSKILL "$1" "$n lines" "SKILL.md over $SKILL_MAX lines - move what is read on demand to references/"
  return 0
}

# The house plain-ASCII rule (see the Writing Style section of CLAUDE.md). One
# finding per skill, not per character, so the baseline stays stable while a
# skill is being cleaned up and disappears entirely once it is clean.
check_ascii() {
  local skill="$1" f="$2" n
  n=$(grep -c -P '[\x{2014}\x{2013}\x{2192}\x{2190}\x{2265}\x{2264}\x{2026}\x{00A7}\x{00B7}]' "$f" 2>/dev/null || true)
  [ "${n:-0}" -gt 0 ] && add NONASCII "$skill" "$(basename "$f")" "$n line(s) with non-ASCII punctuation (em dash, arrow, ellipsis...)"
  return 0
}

# body_lines FILE - each line after the frontmatter as "<line number>: <text>".
body_lines() { awk 'NR==1 && /^---$/ {fm=1; next} fm && /^---$/ {fm=0; next} !fm {print NR": "$0}' "$1"; }

# Claude Code (2.1.325) runs /\$(\d+)(?!\w)/ over the body after the frontmatter and
# swaps in argument N when it exists; `${1}` and `$(1)` do not match, so code keeps
# working and the finding names the lines.
check_argsub() {
  local lines
  lines=$(body_lines "$2" | grep -P '\$\d+(?!\w)' | cut -d: -f1 | paste -sd, -)
  [ -n "$lines" ] && add ARGSUB "$1" "SKILL.md:$lines" "\$N in the body becomes argument N when the skill is called with arguments"
  return 0
}

# gh-workflows' metadata.replaces denies `gh run watch` and `gh pr checks --watch`, so a skill that
# hands a session one sends it into the hook. A bare `gh run watch` names the form; one with a run
# to watch is an instruction. Only a "Never" right before the quoted command clears it: one
# elsewhere on the line may be about something else.
check_gh_watch() {
  local lines
  lines=$(body_lines "$2" | sed -E 's/[Nn]ever `gh [^`]*`//g' | grep -v 'skill-drift: ignore' \
    | grep -E 'gh( (-R|--repo)[ =][^ ]+)* (run watch +["$<0-9]|pr checks[^`|;]* --watch)' | cut -d: -f1 | paste -sd, -)
  [ -n "$lines" ] && add GHWATCH "$1" "SKILL.md:$lines" "teaches a gh watch the hook denies (gh-workflows metadata.replaces)"
  return 0
}

# Claude Code keeps its account token out of the shells it opens, so a child started as the bare
# binary finds only an old login and fails "Run `claude auth login`"; `claude-acct run` hands it one.
check_bare_claude() {
  local lines
  lines=$(body_lines "$2" | sed -E 's/[Nn]ever `[^`]*`//g' \
    | grep -E '\.local/bin/claude"?( [^`|;]*)? (-p|--print)([^a-z-]|$)' | cut -d: -f1 | paste -sd, -)
  [ -n "$lines" ] && add BARECLAUDE "$1" "SKILL.md:$lines" "starts the claude binary with no account token - start it through claude-acct run"
  return 0
}

check_heading() {
  grep -qE "^${HEADING}[[:space:]]*$" "$2" || add NOHEADING "$1" SKILL.md "no '$HEADING' heading"
  return 0
}

# agent-queue's add decides which adds may enter the queue: pull_ok admits --running, a plan's phases
# (--plan), the board's own pull (a caller of kind dispatch or land, derived, never claimed) or the human's hand (fleet src/queue/add.rs Caller::hand: no --from, or --from human).
# Any other --from is board-only, so an example that shows one as a queued item sends a
# reader to an exit 5 with nothing started. Only a concrete --from value is decidable: a
# placeholder (`--from <src>`, `--from "$x"`) names no source, and an add with no
# --from depends on who calls it. A line that names the outcome (exit 5, Admission,
# board-only), or a lead-in line ending in ":" right above it that does, is already
# telling the truth. tests/unit/agent_queue/agent_queue_admission.bats pins pulls and Caller::hand,
# so a change there points back here.
check_admit() {
  local hit
  grep -qF "agent-queue add" "$2" || return 0
  while IFS= read -r hit; do
    add ADMIT "$1" "$(basename "$2"):${hit%%|*}" "${hit#*|}: it exits 5 and queues nothing (QUEUE.md \"Admission\")"
  done < <(awk '
    # A fence line ending in \ continues the command on the next line.
    { if (buf == "") start = FNR; buf = buf $0 }
    /\\[[:space:]]*$/ { sub(/\\[[:space:]]*$/, "", buf); buf = buf " "; next }
    {
      line = buf; buf = ""; lead = prev; prev = line
      if (line ~ /skill-drift: ignore/ || line ~ /Admission|exits? 5|board-only/) next
      if (lead ~ /Admission|exits? 5|board-only/ && lead ~ /:[[:space:]]*$/) next
      rest = line
      while ((i = index(rest, "agent-queue add")) > 0) {
        pre = substr(rest, 1, i - 1); rest = substr(rest, i + 15)
        seg = rest; sub(/`.*/, "", seg)
        if (seg ~ /--running/ || seg ~ /--plan/) continue
        if (!match(seg, /--from[[:space:]]+["\047]?([^[:space:]"\047`<]|<[^>]*>)+/)) continue
        v = substr(seg, RSTART, RLENGTH); sub(/^--from[[:space:]]+["\047]?/, "", v)
        if (v == "human" || v ~ /^[<$\[{]/) continue
        print start "|`--from " v "` with no --running is board-only"
      }
    }' "$2")
  return 0
}
# Rust or bash: Bash: text checks over skill docs | carried by: stays | system: notes
