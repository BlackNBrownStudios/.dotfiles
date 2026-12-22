# shellcheck shell=bash
# store-sync's follow of renumbered board rows, sourced by .local/bin/store-sync at start: when a merge gave a row a
# new id, the queue items and plans that named it follow. The sync's exit runs follow_merges, `store-sync
# follow-renumbered` runs follow_renumbered; they use its g, log, STORE_NAME and RENUMBER_SEEN.

# renumbered_rows <merge>: each row the merge's board driver gave a new id (cmd_merge_board step 1), as
# `<project>\t<old>\t<new>\t<this side's words>\t<the other host's words>\t<plans>`, where <plans> are the slugs of
# the plans that name the row, space-separated: the `#plan/<slug>` tags of an epic( row (plan_epic_propose files them)
# and the plan of a phase row's brief, `Phase N of the plan <path>` (add --plan writes it): a row of the first parent that
# stands in the merge under an id neither parent has, where the second parent took the old id too, in any file
# of the project. Ids anywhere on the line are masked when the lines are compared, since the
# driver moves `#after/` refs too.
renumbered_rows() {
  local m="$1" f
  g rev-parse -q --verify "$m^2" >/dev/null || return 0
  # Every tree whose sheets renumber (apply_merge_drivers): the personal one, a profile's, a job's.
  g diff --no-renames --name-only "$m^1" "$m" -- lab employment |
    grep -E '^(lab|lab/[^/]+|employment/jobs/[^/]+)/projects/[^/]+/[^/]+/README\.md$' |
    while IFS= read -r f; do
      awk -v proj="$(sed -E 's#/README\.md$##; s#.*/##' <<<"$f")" -v re='<!-- id:[a-z][a-z0-9]*-[0-9]+' '
        function mask(s) { gsub(/[a-z][a-z0-9]*-[0-9]+/, "#", s); return s }
        function words(s) { sub(/^[ \t]*- \[.\] /, "", s); sub(/<!--.*/, "", s); gsub(/#[^ ]+/, "", s); return s }
        function plans(s,  o) {
          if (s !~ /^[ \t]*- \[.\] epic\(/) return ""
          sub(/<!--.*/, "", s)
          while (match(s, /#plan\/[a-z0-9][a-z0-9._-]*/)) { o = o (o == "" ? "" : " ") substr(s, RSTART + 6, RLENGTH - 6); s = substr(s, RSTART + RLENGTH) }
          return o
        }
        function brief(s) {
          if (!match(s, /Phases? [0-9]+( and [0-9]+)* of the plan [^ :]+\.md/)) return ""
          s = substr(s, RSTART, RLENGTH - 3)
          # A slug plan_row_follow takes, or none: a path it refuses would fail the follow on every sync.
          return sub(/.*\//, "", s) && s ~ /^[A-Za-z0-9][A-Za-z0-9._-]*$/ ? s : ""
        }
        # A row, then the detail lines under it: cur is the row they belong to.
        FILENAME == ARGV[1] && /^[ \t]*- \[.\] / { cur = match($0, re) ? substr($0, RSTART + 8, RLENGTH - 8) : ""; named[cur] = plans($0) }
        FILENAME == ARGV[1] && cur != "" && (b = brief($0)) != "" && index(" " named[cur] " ", " " b " ") == 0 { named[cur] = named[cur] (named[cur] == "" ? "" : " ") b }
        match($0, re) {
          id = substr($0, RSTART + 8, RLENGTH - 8)
          if (FILENAME == ARGV[1]) { one[id] = $0; k = mask($0); n[k]++; at[k] = id }
          else if (FILENAME == ARGV[2]) two[id] = $0
          else if (!(id in one) && !(id in two) && n[k = mask($0)] == 1 && (at[k] in two))
            printf "%s\t%s\t%s\t%s\t%s\t%s\n", proj, at[k], id, words(one[at[k]]), words(two[at[k]]), named[at[k]]
        }' <(g show "$m^1:$f" 2>/dev/null) <(g grep -h -F '<!-- id:' "$m^2" -- "${f%/README.md}" 2>/dev/null) \
        <(g show "$m:$f" 2>/dev/null)
    done
}

# follow_renumbered <merge>...: each active queue item on a row a merge renumbered follows it to the new id
# (agent-queue rehome --to), when the item's words share more with this side's row than with the other
# host's row on the old id: both hosts' items can name the old id, and only this side's row moved. The
# plans that name a renumbered epic or phase row follow it too (follow_plans).
# rc 1 when the queue could not be read or a rehome or plan rewrite failed, so follow_merges reads those merges again.
follow_renumbered() {
  local m p x y ours theirs plans slug items out aq rc=0 hint
  # Under systemd the login PATH is absent, as for notify.
  aq=$(command -v agent-queue 2>/dev/null) || aq="$HOME/.local/bin/agent-queue"
  [ -x "$aq" ] || { log "renumber: no agent-queue here, so no queue item followed a renumbered row"; aq=''; }
  for m in "$@"; do
    while IFS=$'\t' read -r p x y ours theirs plans; do
      [ -n "$y" ] || continue
      # shellcheck disable=SC2086 # plans is a space-separated list of slugs
      [ -z "$plans" ] || follow_plans "$p" "$x" "$y" "$m" $plans || rc=1
      [ -n "$aq" ] || continue
      hint="agent-queue rehome $x --from $p --board $p --to $y --slug <slug>"
      items=$("$aq" list --json --state active 2>/dev/null) && out=$(jq -r --arg r "$p:$x" --arg o "$ours" --arg t "$theirs" '
        def words: ascii_downcase | [scan("[a-z0-9]{3,}")] | unique;
        def shared($w): . - (. - $w) | length;
        select((.row // ((.from // "") | ltrimstr("board:")) | ascii_downcase) == ($r | ascii_downcase))
        | ("\(.title // "") \(.task // "" | split("\n")[0])" | words) as $i
        | select(($i | shared($o | words)) > ($i | shared($t | words))) | .slug' <<<"$items") ||
        { log "renumber: $p:$x is now $y, and the queue could not be read; its item needs $hint"; rc=1; continue; }
      [ -n "$out" ] || log "renumber: $p:$x is now $y, and no active item followed it; an item that works it needs $hint"
      while IFS= read -r slug; do
        [ -n "$slug" ] || continue
        if [[ "$("$aq" rehome "$x" --from "$p" --board "$p" --to "$y" --slug "$slug" 2>&1)" == *"$slug: row $p:$y"* ]]; then
          log "renumber: $slug follows its row $p:$x to $y (merge $(g rev-parse --short "$m"))"
        else
          log "renumber: $slug works $p:$x, now $y, and rehome failed; run ${hint/<slug>/$slug}"; rc=1
        fi
      done <<<"$out"
      waits_on_renumbered "$p" "$x" "$y" <<<"$items"
    done < <(renumbered_rows "$m")
  done
  return "$rc"
}

# waits_on_renumbered <project> <old> <new>, the active items on stdin: name each item whose after: holds the old
# id and no item's slug (agent-queue set after=, ar-10810). Nothing on the item says which host's row it meant, and
# both rows exist, so the choice is said, never guessed.
waits_on_renumbered() {
  local w
  w=$(jq -rs --arg x "$2" 'if any(.[]; .slug == $x) then empty else .[] | select((.after // "") | split(" ") | index($x)) | .slug end' | paste -sd' ')
  [ -z "$w" ] || log "renumber: $1:$2 is now $3, and $w waits after $2; if it meant this side's row, run agent-queue set <slug> after=$3"
}

# follow_plans <project> <old> <new> <merge> <slug>...: each plan the renumbered row names (renumbered_rows) names
# the new id on its `epic:` line, or on the phase line that row stands for (plan_row_follow), so it does not point at
# the other host's row on the old id (ar-10171). rc 1 when a rewrite failed, so the merge is read again (a plan already
# rewritten is not rewritten twice); a host with no plan store logs it and moves on, as one with no agent-queue does.
follow_plans() {
  local p="$1" x="$2" y="$3" m="$4" s out rc=0
  shift 4
  for s; do
    # a subshell: the plan reader's load stays out of this shell
    out=$(. "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../lib/plan-phases.sh" && plan_row_follow "$x" "$y" "$s" 2>&1)
    case $? in
      0) if [ -n "$out" ]; then log "renumber: plan $s follows its row $p:$x to $y (merge $(g rev-parse --short "$m"))"
         else log "renumber: $p:$x is now $y, and no line of a plan $s.md names $x; a line that means this row needs $y"; fi ;;
      2) log "renumber: $p:$x is now $y, and this host has no plan store or agent-queue build to rewrite plans with; plan $s.md needs $y where it names $x" ;;
      *) log "renumber: plan $s names $p:$x, now $y, and the rewrite failed${out:+ ($out)}; write $y where it names $x"; rc=1 ;;
    esac
  done
  return "$rc"
}

# follow_merges: follow_renumbered over each merge on HEAD's first-parent line since the last sync read
# (RENUMBER_SEEN), so a merge made by hand in the store is followed too. A first run, or a seen commit HEAD
# no longer holds, only records HEAD; a follow that failed records nothing, so the next sync tries again.
follow_merges() {
  local seen ms=()
  [ "$STORE_NAME" = notes ] || return 0
  seen=$(cat "$RENUMBER_SEEN" 2>/dev/null)
  if [ -n "$seen" ] && g merge-base --is-ancestor "$seen" HEAD 2>/dev/null; then
    mapfile -t ms < <(g rev-list --merges --first-parent --reverse "$seen..HEAD")
    [ "${#ms[@]}" -eq 0 ] || follow_renumbered "${ms[@]}" || return 0
  fi
  mkdir -p "$SYNC_DIR" && g rev-parse HEAD > "$RENUMBER_SEEN"
}
