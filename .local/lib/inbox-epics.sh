# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather than a shebang.
#
# inbox-epics.sh: which epic a row the inbox agents write belongs to. The model picks a feature epic
# from the open ones, or names a new one, and code checks the pick, because `#of/` is not refused at
# write time: an id the model invents would sit on the row as a dangling parent until `notes doctor
# --projects` found it. A row left with no `#of/` goes under its system's standing epic, which
# `notes ptask` links (`~/.local/src/docs/lifecycle.md`, "What an epic is").
# It also holds read_board, the one board read both inbox runners make.

# REASONS_TSV: the priority reasons notes reads (a runner that sets its own keeps it).
: "${REASONS_TSV:=$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.config/inbox-triage/rules/priority-reasons.tsv}"

# reason_priority <slug>: the priority the reason gives in REASONS_TSV, or nothing for a slug the
# list does not have.
reason_priority() { awk -F'\t' -v s="$1" '$1 == s && $1 !~ /^#/ { print $2; exit }' "$REASONS_TSV"; }

# epics_open <board json>: `id<TAB>project<TAB>title` for every open epic.
epics_open() {
  jq -r '.rows[] | select(.type == "epic" and .state != "done" and .id != null)
    | "\(.id)\t\(.project)\t\(.text)"' <<<"$1" | cut -c1-160
}

# epics_of <project> <epics>: the lines of `epics_open` that are this project's.
epics_of() { awk -F'\t' -v p="$1" '$2 == p' <<<"$2"; }

# epic_known <id> <project> <epics>: is this an open epic of the project?
epic_known() { [ -n "$1" ] && grep -qxF -- "$1" <<<"$(epics_of "$2" "$3" | cut -f1)"; }

# epic_checked <row> <project> <epics>: the row with any `#of/` off it that names no open epic of
# the project. The row is the person's words, so a bad pick costs the tag and never the row.
epic_checked() {
  local w out=() words
  read -r -a words <<<"$1"
  for w in "${words[@]}"; do
    [[ "$w" == '#of/'* ]] && ! epic_known "${w#\#of/}" "$2" "$3" && continue
    out+=("$w")
  done
  printf '%s\n' "${out[*]}"
}

# systems_of <project>...: one `<project>: <id>, <id> (also: <alias>=<id>, ...)` line per project
# that has a system list (`project-stage-check --list`, the vocabulary `notes ptask` links by);
# nothing for one that has none, whose rows then take a free area word.
systems_of() {
  local p
  for p in "$@"; do
    project-stage-check "$p" --list 2>/dev/null | awk -F'\t' -v p="$p" '
      { ids = ids (ids == "" ? "" : ", ") $1
        n = split($3, a, ","); for (i = 1; i <= n; i++) if (a[i] != "") al = al (al == "" ? "" : ", ") a[i] "=" $1 }
      END { if (ids != "") print p ": " ids (al == "" ? "" : " (also: " al ")") }'
  done
}

# untagged <text>: the words without their hashtags (`#p:`, `#from/`, a priority), one space apart.
untagged() { sed -E 's/(^| )#[A-Za-z][A-Za-z0-9_/:.-]*//g; s/ +/ /g; s/^ //; s/ $//' <<<"$1"; }

# epic_new <project> <epic text>: file a model's new feature epic on the project's human sheet,
# tagged #new, and print its id; an open twin's id when it is already there. Nothing, and exit 1,
# when the text is not `epic(<system>): <outcome>` or `notes` refuses it (no such system, a
# standing title): the rows are then filed without it and `notes ptask` puts them under their
# standing epics. A dry run prints what it would run and exits 2. Run in the caller's shell (not
# `$(...)`), it leaves EPIC_TWIN=1 when the id is an open twin's, and EPIC_WHY the reason for an exit 1.
epic_new() {
  local p="$1" text out rc=0
  EPIC_TWIN="" EPIC_WHY=""
  text="$(untagged "$2")"
  [[ "$text" =~ ^epic\(([a-z][a-z0-9-]*)\):\ .+ ]] || { EPIC_WHY="not epic(<system>): <outcome>"; return 1; }
  if [ "${DRY:-0}" = 1 ]; then printf 'would run: notes ptask %q add -- %q\n' "$p" "$text #new" >&2; return 2; fi
  # The add names inbox-triage, so from an intake runner's unit (inbox-triage or inbox-plan) `notes`
  # checks the system against `project-stage-check <p> --list` and files the epic directly; from
  # any other caller it goes to the outbox (exit 4), and the rows file without it.
  out="$(AGENTCTL_NAME=inbox-triage notes ptask "$p" add -- "$text #new" 2>&1)" || rc=$?
  if [ "$rc" != 0 ] && [ "$rc" != 3 ]; then
    EPIC_WHY="$(grep . <<<"$out" | tail -n 1 | sed 's/^Error: //' | cut -c1-160)"
    EPIC_WHY="${EPIC_WHY:-notes exited $rc}"
    return 1
  fi
  [ "$rc" = 3 ] && EPIC_TWIN=1
  # A new epic prints its row; a twin is named on the refusal line. Either carries the id.
  sed -nE 's/.*epic\(.*<!--(.*[[:space:]])?id:([^[:space:]]+).*/\2/p' <<<"$out" | tail -n 1 | grep . \
    || { EPIC_WHY="notes printed no epic id"; return 1; }
}

# under_epic <row> <id>: the row with `#of/<id>` added unless it names a parent already.
under_epic() {
  [[ " $1 " == *' #of/'* ]] && { printf '%s\n' "$1"; return; }
  printf '%s #of/%s\n' "$1" "$2"
}

# epic_standing <id> <project> <epics>: is this an open standing epic of the project, the one
# `notes ptask` links a row to by its area (`<system> to standard`)?
epic_standing() { epics_of "$2" "$3" | awk -F'\t' -v id="$1" '$1 == id && tolower($3) ~ / to standard$/ { f = 1 } END { exit !f }'; }

# reparent_args <project> <current parent> <epic> <epics>: the `notes ptask tag` options that put a
# row under <epic>, one a line, or nothing (exit 1) when it stays where it is. `tag` is the one verb
# that re-parents: `edit` keeps a row's `#of/` and refuses a `--text` naming another (#3267). An
# unparented row takes any open epic of its project. A row under its standing epic moves only to a
# feature epic, since the area already chose the standing one. A row under a feature epic, or under a
# row that is not an epic (a planned row's split), keeps its parent: someone chose it.
reparent_args() {
  local p="$1" cur="$2" new="$3" epics="$4"
  [ -n "$new" ] && [ "$new" != "$cur" ] && epic_known "$new" "$p" "$epics" || return 1
  if [ -n "$cur" ]; then
    epic_standing "$cur" "$p" "$epics" && ! epic_standing "$new" "$p" "$epics" || return 1
    printf '%s\n' --remove "of/$cur"
  fi
  printf '%s\n' --add "of/$new"
}

# parent_word <text>: the id of the last `#of/<id>` in the words, or nothing.
parent_word() { grep -oE '(^| )#of/[^ ]+' <<<"$1" | tail -n 1 | sed 's/.*#of\///'; }

# no_parent <text>: the words without any `#of/` tag, one space apart.
no_parent() { sed -E 's/(^| )#of\/[^ ]+//g; s/  +/ /g; s/^ //; s/ $//' <<<"$1"; }

# own_parent <line> <project> <board json>: the id the line's own last `#of/<id>` names, when that is
# an open row of the project, epic or not; nothing (exit 1) otherwise. The writer chose it: a session
# splitting an L row files its children under that row, and the model, told to pick only epics, would
# drop the link (epic_checked strips any non-epic), leaving the L row looking unsplit to dispatch.
own_parent() {
  local id
  id="$(parent_word "$1")"
  [ -n "$id" ] && jq -e --arg id "$id" --arg p "$2" \
    'any(.rows[]?; .id == $id and .project == $p and .state != "done")' >/dev/null <<<"$3" || return 1
  printf '%s\n' "$id"
}

# row_checked <row> <project> <epics> <line> <board json> [<rows>]: a model's row as route files it from
# <line>: epic_checked, then under the line's own parent (own_parent) when it has one, whatever epic the
# model picked. The line's gates (line_words) go on every row, since each is part of the work that waits, and
# its #pts/ replaces the row's own when the line files as one row (<rows>, default 1): a session's split
# child, sized by the session that split it; the model drops both (ar-5551). A line the model splits
# further leaves each row its own size. An empty row stays empty, and an `epic(` row keeps its own parent.
row_checked() {
  local r of
  r="$(why_checked "$(epic_checked "$1" "$2" "$3")")"
  of="$(own_parent "$4" "$2" "$5")" && [ -n "$(no_parent "$r")" ] && [[ "$r" != epic\(* ]] \
    && r="$(no_parent "$r") #of/$of"
  [ -z "$r" ] || r="$(why_checked "$(line_words "$r" "$4" "${6:-1}")")"   # again: line_words copies the line's own #why/
  printf '%s\n' "$r"
}

# why_checked <row>: <row> with each `#why/<slug>` made a slug of the reasons list, which notes refuses
# anything else as (ar-8464: a model cut a slug short, `#why/runtim`, and the line was refused for
# good). `_` reads as `-`; a prefix of exactly one reason is completed to it; any other slug is dropped,
# so line_words puts the line's own reason back, or the intake gate asks for one and the line is
# retried, never refused on a word it cannot read. An unreadable list leaves the row as it is.
why_checked() {
  local r="$1" t slug s out=()
  local -a words slugs hit
  [ -r "$REASONS_TSV" ] || { printf '%s\n' "$r"; return 0; }
  case "$r" in *'#why/'*) ;; *) printf '%s\n' "$r"; return 0 ;; esac
  # a reason only a verify pass or fleet-triage may give ("; only ...") is kept when written in full but never a completion: the gate refuses it on a new row
  mapfile -t slugs < <(awk -F'\t' '$1 !~ /^#/ && NF >= 2 { print $1 (($3 ~ /; only /) ? "\t-" : "") }' "$REASONS_TSV")
  read -r -d '' -a words <<<"$r" || true
  for t in "${words[@]}"; do
    case "$t" in
      '#why/') ;;   # a cut right after the slash names nothing
      '#why/'?*)
        slug="${t#'#why/'}"; slug="${slug//_/-}"; hit=()
        for s in "${slugs[@]}"; do
          [ "${s%$'\t'-}" = "$slug" ] && { hit=("$slug"); break; }
          [[ "$s" == *$'\t-' ]] || { [[ "$s" == "$slug"* ]] && hit+=("$s"); }
        done
        [ "${#hit[@]}" = 1 ] && out+=("#why/${hit[0]}") ;;
      *) out+=("$t") ;;
    esac
  done
  ( IFS=' '; printf '%s\n' "${out[*]}" )   # joined by a space, whatever the caller's IFS
}

# line_gate <word>: whether <word> is an #at/, #pr/, #hold/ or #needs/ tag in the whole form its reader takes, so
# prose naming one (`#at/2026-12-26`, `#pr/12`) is not copied to a row the writer would then refuse or hold.
line_gate() {
  local day='[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])/'
  [[ "$1" =~ ^#at/($day)?([01][0-9]|2[0-3])[0-5][0-9]$ || "$1" =~ ^#pr/[^/]+/[^/]+/[0-9]+$ || "$1" =~ ^#hold/[A-Za-z0-9][A-Za-z0-9._-]*$ || "$1" =~ ^#needs/[a-z][a-z-]*$ ]]
}

# line_words <row> <line> [<rows>]: <row> with the line's #after/, #at/, #pr/ and #hold/ gates
# (a row filed without its #at/ starts at once, ar-11238), its #needs/ (without it the row starts on a
# machine that cannot run it, ar-11375), its #why/ reason when the row
# names none (the intake gate reads the row's, gate.rs refusal_in), and its #pts/ in place of the row's
# own when the line files as <rows> 1 (the default): a model writing the row drops them all. A reason
# put back brings its priority (with_reason). A tag in a code span is quoted, not set, and one that ends a
# clause loses its punctuation.
line_words() {
  local r="$1" t why=''
  local -a words
  # shellcheck disable=SC2016 # sed source: a pair of backticks, not a command
  read -r -d '' -a words < <(sed 's/`[^`]*`/ /g' <<<"$2") || true
  for t in "${words[@]}"; do
    [[ "$t" != '#'* ]] || while [[ "$t" == *[,.\;:\)] ]]; do t="${t%?}"; done
    case "$t" in
      '#at/'* | '#pr/'* | '#hold/'* | '#needs/'*) line_gate "$t" || continue ;;&
      '#after/'?* | '#at/'* | '#pr/'* | '#hold/'* | '#needs/'*) [[ " $r " == *" $t "* ]] || r="$r $t" ;;
      '#why/'?*) [ -n "$why" ] || [[ " $r" == *" #why/"* ]] || why="$(why_checked "$t")" ;;
      '#pts/'?*) [ "${3:-1}" = 1 ] && r="$(sed -E 's/(^|[[:space:]])#pts\/[^[:space:]]*//g' <<<"$r") $t" ;;
    esac
  done
  [ -z "$why" ] || r="$(with_reason "$r" "$why")"
  printf '%s\n' "$r"
}

# with_reason <row> <#why/slug>: <row> plus the reason, and a priority the row types replaced by the
# reason's own: notes refuses a row whose reason is another priority's, and the model types a session
# line #normal whatever reason the line gave, so a #why/red-main line was refused at every sweep and
# its fault never reached the board (ar-10096, about 30 lines from 2026-12-10). A row with no priority
# gets the reason's too, as notes gives a new row (reasons.rs `priced`). A slug the list does not have
# gets the reason alone. So does an epic (a row that starts `epic(` after its tags), which loses a typed
# priority too: notes refuses one on an epic.
with_reason() {
  local r="$1" prio='' t epic=''
  local -a words out=()
  [[ "$r" =~ ^[[:space:]]*(#[^[:space:]]+[[:space:]]+)*epic\( ]] && epic=1
  [ -n "$epic" ] || [ ! -r "$REASONS_TSV" ] || prio="$(reason_priority "${2#'#why/'}")"
  [ -n "$prio$epic" ] || { printf '%s %s\n' "$r" "$2"; return 0; }
  read -r -d '' -a words <<<"$r" || true
  for t in "${words[@]}"; do
    case "${t,,}" in '#urgent' | '#high' | '#normal' | '#low') ;; *) out+=("$t") ;; esac
  done
  ( IFS=' '; printf '%s\n' "${out[*]} $2${prio:+ #$prio}" )   # joined by a space, whatever the caller's IFS
}

# unparented <row>...: does any row name no `#of/` parent? A model's new epic is filed only when a row
# would go under it (under_epic skips a row with a parent), never to sit with no children.
unparented() {
  local r
  for r in "$@"; do [[ " $r " == *' #of/'* ]] || return 0; done
  return 1
}

# read_board [flag...]: `notes board --json [flag...]` into BOARD (the priority pass adds --later),
# which holds the board only when it returns 0. A failed read puts notes' own first error line and
# exit code in the log (the caller's say) and the pass's reason (proof_why), so the red it raises
# names its cause.
read_board() {
  local err rc why
  err="$(mktemp)"
  BOARD="$(notes board --json "$@" 2>"$err")"; rc=$?
  if [ "$rc" != 0 ]; then
    why="$(grep -m1 '[^[:space:]]' "$err" | clean 120)"
    why="notes board --json${*:+ $*} failed (exit $rc)${why:+: $why}"
    say "$why"; proof_why "$why"
  fi
  rm -f -- "$err"
  return "$rc"
}
# Rust or bash: Rust: plans, routes and cuts over the board lines notes-cli owns | carried by: outbox: the inbox runners, wave-roll and release-cut in Rust | system: notes
