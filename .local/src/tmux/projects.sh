#!/usr/bin/env bash
# projects.sh - Prefix+p, the projects finder. Every profile's projects in one short list,
# main ones first, each with its stage and open count; the selected project's card and open
# rows show on the right. Enter opens the project's sheet in the hub notes editor and puts the
# hub's Projects tab on that project (where tasks are added, moved, edited, rewaved and closed)
# without going there; b goes to that tab instead.
# a, g and c reach the repo the project lives in (project-map.json, via project_repo_path):
# its agents in the agent panel, its session, or a new Claude in a fresh worktree of it.
#
# Usage: projects.sh [verb]
#
# Verbs:
#   (no verb)              open the switcher
#   --list [--drafts]      the project rows, TSV `profile name sheet label counts`, where
#                          label is the number and name, the part search reads, and counts
#                          the stage, open rows and urgent ones. Sorted prod, beta,
#                          alpha, unstaged, then by open count. Drafts only with --drafts.
#   --preview <prof> <name>  the project's card over its open rows, the hub Projects tab's own
#                          text (`hub --once`), at the preview's width
#   --open <prof> <name> <sheet>  the sheet in the hub notes editor, the hub Projects tab
#                          set to the project behind it
#   --board <prof> <name>  show the hub Projects tab on one project and go to its window
#   --repo <name>          the checkout the project lives in, or exit 1 for a notes-only one
#   --key <view> <key>     the fzf action a key runs in a view (list). The keys mean one
#                          thing while you browse and type themselves while you search, so the
#                          choice is made here at keypress time, where a test can see it.
#   --help, -h             this text
#
# Keys, project list (it opens in hotkey mode, no input line):
#   1-9 / Enter / o  the sheet in the hub notes editor   j k  move   /  search (Esc: leave
#   the box, clear, quit)   b  hub Projects tab   n  new project   d  show/hide drafts
#   a  its agents (agent panel)   g  its repo's session   c  new Claude in a fresh worktree
#   s  set stage   x  archive   ctrl-/  preview below, hidden, back   q / Esc  quit
#
# The preview and the hub are one reader: the card, its release window and the rows all
# come from hub-core, so the popup and the hub cannot disagree (docs/dashboards.md rule 8).
#
# Every write here is a `notes` CLI call, so the CLI stays the only writer of a sheet or an index.
# The counts come from one `notes projects --stats` call. Enter is `tmx open hub <sheet>`: the
# hub world's landing nvim (~/.notes), wherever the popup was opened from.

SELF="$(realpath "${BASH_SOURCE[0]}")"
. "${SELF%/*}/panel-lib.sh" || exit 1
# shellcheck source=../../../.config/shared-hooks/project-name.sh
. "${PROJECT_NAME_LIB:-${SELF%/*}/../../../.config/shared-hooks/project-name.sh}" || exit 1

# The ladder, least to most real, from its one definition in notes-cli.
PROJECTS_STAGES="${PROJECTS_STAGES:-$(notes projects --stages 2>/dev/null)}"

Q="$(printf '%q' "$SELF")"

# --- Rows ---
# A row is the summary: number, name, stage, open count, and urgent in red when there is any.
# The rest (profile, version, progress, ETA, high and low, the agent board) is the preview's
# card, so the widest row fits the side layout's list, 47 columns at a 144-column client. That
# is why urgent is `!N` (tests/ui/projects_finder.bats renders it).
# A draft's name is dim, so with d on the drafts read as drafts.
cmd_list() {
  local drafts=0
  [ "${1:-}" = --drafts ] && drafts=1
  # Most real first, then no stage (a question), then draft last.
  notes projects --stats | awk -F'\t' -v drafts="$drafts" -v ladder="$PROJECTS_STAGES" '
    BEGIN { n = split(ladder, L, " "); for (i = 1; i <= n; i++) at[L[i]] = i }
    function rank(s) { return s == "draft" ? n : s == "" || !(s in at) ? n - 1 : n - at[s] }
    $3 == "draft" && !drafts { next }
    { printf "%d\t%09d\t%s\n", rank($3), 999999999 - $5, $0 }
  ' | sort -t "$PANEL_TAB" -k1,1n -k2,2 | cut -f3- | awk -F'\t' \
    -v H="$C_HEAD" -v D="$C_DIM" -v A="$C_ACC" -v E="$C_ERR" -v O="$C_OFF" '
    # Column 1, the profile, is not shown but stays: the writes and the hub request pass it on.
    { row[NR] = $0; if (length($2) > w) w = length($2) }
    END {
      for (i = 1; i <= NR; i++) {
        split(row[i], f, "\t")
        n = (i <= 9) ? i : " "
        c = (f[5] > 0) ? sprintf("%d open", f[5]) : D "clear" O
        if (f[6] > 0) c = c sprintf("  %s!%d%s", E, f[6], O)
        printf "%s\t%s\t%s\t%s %s%-*s%s\t %s%-5s%s  %s\n", f[1], f[2], f[11],
          n, (f[3] == "draft" ? D : H), w, f[2], O, A, f[3], O, c
      }
    }'
}

# --- Preview ---
# The hub Projects tab's text for one project: its card, then its open rows. fzf sets
# FZF_PREVIEW_COLUMNS, so the card wraps to the pane. Without hub it says so instead of failing.
cmd_preview() {
  if ! panel_have hub; then
    panel_hint 'hub not on PATH: no card to show'
    return 0
  fi
  COLUMNS="${FZF_PREVIEW_COLUMNS:-80}" hub --once --tab "projects $1/$2"
}

# --- Keys ---
# The fzf action for <key> in <view>, printed for a `transform:` bind. While the input is
# showing ($FZF_INPUT_STATE = enabled) a printable key types itself; otherwise it is a
# hotkey. Placeholders ({1}, {2}, {3}) are left for fzf to fill and quote, so a project's own
# name never has to survive being spliced into an action string.
#
# The accept actions print a word (`enter`, `board`, ...) above the row, which is what cmd_pick
# reads back to know what to do.
cmd_key() {
  local view="$1" key="$2" typing=0 drafts='' state=main
  [ "${FZF_INPUT_STATE:-}" = enabled ] && typing=1
  case "${FZF_PROMPT:-}" in all*) drafts=' --drafts' state=drafts ;; esac
  # After a write the list reloads with the drafts as they were.
  local relist="reload($Q --list$drafts)"

  # Esc steps out one layer at a time: leave the search box keeping its results (so a
  # hotkey can act on the row you searched for), then clear the filter, then quit or go
  # back. See _binds for why clearing is split across esc and esc-after.
  if [ "$key" = esc ]; then
    if [ "$typing" = 1 ]; then
      echo hide-input
    elif [ -n "${FZF_QUERY:-}" ]; then
      echo show-input
    else
      echo abort
    fi
    return 0
  fi
  if [ "$key" = esc-after ]; then
    if [ "$typing" = 1 ]; then echo hide-input; else echo ignore; fi
    return 0
  fi
  if [ "$key" = enter ]; then
    echo "print(enter)+accept"
    return 0
  fi
  # Printable keys type themselves while searching.
  if [ "$typing" = 1 ]; then
    echo "put($key)"
    return 0
  fi

  case "$view:$key" in
  *:j) echo down ;;
  *:k) echo up ;;
  *:/) echo show-input ;;
  list:[1-9]) echo "pos($key)+print(enter)+accept" ;;
  list:o) echo 'print(enter)+accept' ;;
  list:b) echo 'print(board)+accept' ;;
  list:a) echo 'print(agents)+accept' ;;
  list:g) echo 'print(repo)+accept' ;;
  list:c) echo 'print(claude)+accept' ;;
  list:q) echo abort ;;
  list:n) echo "execute($Q --new)+$relist" ;;
  list:s) echo "execute($Q --stage {1} {2})+$relist" ;;
  list:x) echo "execute($Q --archive {1} {2})+$relist" ;;
  list:d)
    if [ "$state" = drafts ]; then
      echo "change-prompt(projects> )+reload($Q --list)"
    else
      echo "change-prompt(all projects> )+reload($Q --list --drafts)"
    fi
    ;;
  *) echo ignore ;;
  esac
}

# Sets BINDS to the --bind arguments routing every listed key through cmd_key for <view>.
# An array, never word-split output: each bind holds spaces (`--key list j`), and the sandbox
# path holds one by design.
_binds() {
  local view="$1" k
  shift
  BINDS=()
  for k in "$@"; do
    case "$k" in
    # Esc is a chain, not one transform, because fzf 0.74 ignores a query edit while the
    # input is hidden and applies a transform's answer as one batch: `clear-query` from
    # inside the transform never lands. So the transform (esc) shows the input when there
    # is a filter to clear, the bare clear-query runs, and esc-after hides it again. While
    # typing, esc hides the input first and the clear-query is ignored, which is what keeps
    # the filter for a hotkey to act on.
    esc) BINDS+=("--bind=esc:transform($Q --key $view esc)+clear-query+transform($Q --key $view esc-after)") ;;
    *) BINDS+=("--bind=$k:transform:$Q --key $view $(printf '%q' "$k")") ;;
    esac
  done
}

# --- Writes (run inside the popup via fzf execute, so they own the terminal) ---
# Run a `notes` write; on failure show why and wait, so the error is read before the list
# redraws over it.
_write() {
  local out
  if ! out="$("$@" 2>&1)"; then
    printf '%s\n%s\n' "$*" "$out"
    read -rsn1 -p 'press a key '
    return 1
  fi
}

_ask() { # _ask <prompt> -> the trimmed answer on stdout
  local a
  read -rp "$1" a
  a="${a#"${a%%[![:space:]]*}"}"
  printf '%s' "${a%"${a##*[![:space:]]}"}"
}

_choose() { # _choose <prompt> <choices...> -> the one picked
  printf '%s\n' "${@:2}" | fzf "${PANEL_FZF_OPTS[@]}" --no-sort --prompt="$1"
}

cmd_new() {
  local profile name
  profile="$(_choose 'new project in > ' $(notes config --profiles))" || return 0
  name="$(_ask "$profile project name: ")"
  [ -n "$name" ] || return 0
  _write notes --profile "$profile" projects --new "$name"
}

cmd_stage() {
  local stage
  # shellcheck disable=SC2086 # the stage list is a word list on purpose
  stage="$(_choose "$2 stage > " $PROJECTS_STAGES)" || return 0
  _write notes --profile "$1" projects --stage "$2" --set "$stage"
}

cmd_archive() {
  [ "$(_ask "archive $1/$2? [y/N] ")" = y ] || return 0
  _write notes --profile "$1" projects --archive "$2"
}

# --- Board ---
# The hub's Projects tab, opened on the project's rows. `hub tab` reaches a running hub over
# its socket, else the next hub to start takes the request.
cmd_board() {
  panel_need hub tmx
  hub tab projects "$1/$2" && tmx goto hub hub:board
}

# --- Open ---
# Enter: the sheet in the hub notes editor, and the Projects tab set to the same project so
# the board is one window away. The tab request never blocks the sheet: a hub that cannot be
# reached takes it on its next start (see cmd_board).
cmd_open() {
  # A project with no sheet file has nothing to open in the editor: go to its board instead.
  [[ -n "$3" && -f "$3" ]] || { cmd_board "$1" "$2"; return; }
  panel_need hub tmx
  hub tab projects "$1/$2" || true
  tmx open hub "$3" 1
}

# --- Repo ---
# The checkout a project lives in: project-map.json's trackers.<p>.repo, then its paths, the
# lookup fleet-dispatch uses. Several projects can share one repo (every BNB app is platform).
cmd_repo() {
  local dir
  dir="$(project_repo_path "$1")"
  [ -n "$dir" ] && [ -d "$dir" ] || return 1
  printf '%s\n' "$dir"
}

# What a, g and c do once a project is picked. A notes-only project says so and goes back to
# the list, so the press is never silently lost.
_to_repo() {
  local act="$1" name="$2" dir label
  if ! dir="$(cmd_repo "$name")"; then
    panel_hint "$name has no repo in project-map.json (trackers.$name.repo or paths)"
    read -rsn1 -p '  press a key '
    cmd_pick
    return
  fi
  case "$act" in
  # Open the panel searching this directory's basename, leading dot stripped: the panel matches
  # it against each row's target, project and titles (agent-panel search.rs drops the ').
  agents)
    label="${dir##*/}"
    panel_need agent-panel && agent-panel --query "'${label#.}"
    ;;
  repo) "${SELF%/*}/sessionizer.sh" "$dir" ;;
  claude) panel_need wt && wt new --claude -c "$dir" >/dev/null ;;
  esac
}

# --- Picker ---
# The table flags minus --no-sort. An empty query shows the rows in their own order either
# way; a search ranks by match, which is what makes "time" land on time-tangle rather than
# on agent-run(time), the earlier row a scattered match also hits. Ties keep row order.
# No --wrap: a project is one row, and a narrower client clips the tail instead of adding rows.
PROJECTS_FZF_TABLE=(--cycle --tiebreak=index --delimiter="$PANEL_TAB")

# Project search reads the label (number, name, profile) and never the counts: --nth counts
# the fields --with-nth shows, so the label is its own tab field and --tabstop=1 draws the
# tab as one space. Fuzzy over the whole row, "dodg" matched unity-playground through
# playgroun(d) (o)pen planne(d) a(g)ent.
cmd_pick() {
  panel_need fzf notes
  panel_fzf_opts

  # side: the list is short and the popup wide, so the card sits right of it, full height.
  panel_fzf_layout side

  local out profile name sheet
  local -a BINDS
  _binds list j k / 1 2 3 4 5 6 7 8 9 o b a g c q n s x d esc enter
  out="$(cmd_list | fzf "${PANEL_FZF_OPTS[@]}" "${PROJECTS_FZF_TABLE[@]}" \
    --no-input --with-nth=4,5 --nth=1 --tabstop=1 --prompt='projects> ' \
    --header=$'1-9/o sheet  b board  a agents  g repo\nc claude  n new  s stage  x archive  d drafts\n/ search  ctrl-/ layout  q quit  !N urgent' \
    "${PANEL_FZF_LAYOUT[@]}" --preview="$Q --preview {1} {2}" \
    "${BINDS[@]}")" || return 0
  IFS="$PANEL_TAB" read -r profile name sheet _ <<<"${out#*$'\n'}"
  case "${out%%$'\n'*}" in
  enter) cmd_open "$profile" "$name" "$sheet" ;;
  board) cmd_board "$profile" "$name" ;;
  agents | repo | claude) _to_repo "${out%%$'\n'*}" "$name" ;;
  esac
}

# --- The test seam ---
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0

# --- Dispatch ---
case "${1:-}" in
'') cmd_pick ;;
--list) cmd_list "${2:-}" ;;
--preview) cmd_preview "${2:?profile}" "${3:?name}" ;;
--open) cmd_open "${2:?profile}" "${3:?name}" "${4:-}" ;;
--board) cmd_board "${2:?profile}" "${3:?name}" ;;
--repo) cmd_repo "${2:?name}" ;;
--key) cmd_key "${2:?view}" "${3:?key}" ;;
--new) panel_fzf_opts && cmd_new ;;
--stage) panel_fzf_opts && cmd_stage "${2:?profile}" "${3:?name}" ;;
--archive) cmd_archive "${2:?profile}" "${3:?name}" ;;
-h | --help) panel_usage ;;
*) panel_die "unknown verb: $1 (try --help)" ;;
esac
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: notes
