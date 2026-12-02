# shellcheck shell=bash
# agent-queue lib/add.sh: The add (new) and start verbs: building the item text, landing-after, weight and start-at-add, plus filing, linking and prioritising its story row on the board (file_story, owners, brief), and backfill-briefs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# gate: aq-finished-ok
finished_ok() {
  local f from="${3-}" row
  row="${from#board:}"
  [ "$row" != "$from" ] || row=''
  f="$(latest_done "$1")"
  if [ -n "$f" ] && [ "$(fm_get "$f" status)" = ok ] && { [ -z "${2-}" ] || [ "$(fm_body "$f" | awk 'NR==1')" = "$(head -1 <<<"$2")" ]; } &&
    ! { [ -n "$row" ] && row_reopened "$row" "$(fm_get "$f" finished)" "$(fm_get "$f" profile)"; }; then
    printf '%s already finished ok (%s%s): pass --repeat to queue it again as new work\n' \
      "$1" "$(fm_get "$f" finished)" "$(fm_get "$f" pr | sed 's/^./, PR &/')"
    return 0
  fi
  [ -n "$row" ] || return 0
  f="$(row_last_done "$row")"
  [ -n "$f" ] && [ "$(fm_get "$f" status)" = ok ] || return 0
  ! row_reopened "$row" "$(fm_get "$f" finished)" "$(fm_get "$f" profile)" || return 0
  printf '%s already finished ok on its own item %s (%s%s): pass --repeat to queue it again as new work\n' \
    "$row" "$(fm_get "$f" slug)" "$(fm_get "$f" finished)" "$(fm_get "$f" pr | sed 's/^./, PR &/')"
}

# row_last_done <board>:<key> -> the newest done item naming the row (`row:`, or `from: board:`, as
# item_row reads it), as latest_done orders a slug's.
row_last_done() { grep -lixF -e "from: board:$1" -e "row: $1" "$AQ_DIR"/done/*/*.md 2>/dev/null | newest_done; }

# row_reopened <board>:<key> <finished> [<profile>] -> 0 when the notes log shows the row reopened at or
# after <finished> (an item's ISO time): new work since that item. 1 when it shows none, 2 when the log
# cannot be read, or <finished> is empty. A `done` event is no proof of a close: the log carries a worker's events whose board
# write never reached this board (ar-6517: hc-84 and hc-93 closed on razer-laptop, rows still started).
# A row flipped open by hand in nvim writes no event, so it reads 1.
row_reopened() {
  local since days out ts
  [ -n "$2" ] && since=$(date -d "$2" +%s 2>/dev/null) || return 2
  days=$(( ($(date +%s) - since) / 86400 + 2 ))
  out=$(notes ${3:+--profile "$3"} log --project "${1%%:*}" --id "${1#*:}" --action reopened --days "$days" --json 2>/dev/null) || return 2
  while IFS= read -r ts; do
    [ "$(date -d "$ts" +%s 2>/dev/null || echo 0)" -lt "$since" ] || return 0
  done < <(jq -r '.ts' <<<"$out" 2>/dev/null)
  return 1
}

# interrupt_tag <tags> -> whether the item's story row goes through a locked sprint's interrupt lane.
interrupt_tag() { [[ " $1 " == *" interrupt "* || " $1 " == *" #interrupt "* ]]; }

# row_prios <states...> -> {"<board>:<id>": priority} of each open board row an item in those states
# (done aside) works (its row: or from: board: header, ITEM_JQ's .row), one `notes board --json` read,
# or nothing when no item works a row or notes cannot answer (each item then keeps its own line). The
# row is where an item's priority lives (ar-3011): ORDER's row_prio reads it, so a retag re-ranks the
# item. Only the rows items work: the map is bound into the jq program text, and the whole board's
# (4,700 rows) was past the kernel's argument limit, so every ordered list failed. An untagged row reads
# normal in the feed, as fleet-dispatch row_priority maps it.
row_prios() {
  local keys s f files=()
  for s in "$@"; do
    case "$s" in queued | running | waiting | review) for f in "$AQ_DIR/$s"/*.md; do [ ! -e "$f" ] || files+=("$f"); done ;; esac
  done
  [ "${#files[@]}" -gt 0 ] || return 0
  keys="$(awk 'FNR == 1 { fm = 1 } /^---$/ { fm = 0 } fm && sub(/^(row|from): *(board:)?/, "") { sub(/[ \t\r]+$/, ""); if (index($0, ":")) print }' \
    "${files[@]}" /dev/null 2>/dev/null | sort -u)"
  [ -n "$keys" ] || return 0
  notes board --json 2>/dev/null | jq -c --arg keys "$keys" --argjson rank "$PRIO_RANK_JSON" '($keys | split("\n") | map({(.): true}) | add) as $want
    | [.rows[]? | select((.state == "open" or .state == "doing") and .project != null and .id != null
      and ($rank[.priority // ""] != null))
      | {key: "\(.project):\(.id)", value: .priority}
      | select($want[.key])] | from_entries' 2>/dev/null
}

# row_prio_write <file> <priority> -- put the item's new priority on its board row through notes (`ptask
# tag --add`, which replaces the row's one priority tag), as gate_row writes a tag, so the row the
# queue order reads (row_prios) says it too. An item with no row has only its own line. Says the
# command to run by hand when notes fails.
row_prio_write() {
  local row prof
  row="$(item_row "$1")" prof="$(fm_get "$1" profile)"
  [ -n "$row" ] || return 0
  gate_row "$row" "$prof" "$(fm_get "$1" lane)" "$2" ||
    echo "agent-queue: board row ${row#*:} still has its old priority, which the queue order reads: $GATE_HINT" >&2
}

# project_credit <project> <from> <epic> -> the project the item's own evidence names: the sheet its
# row is on (`from: board:<p>:<key>`), else the sheet whose row code the epic id `<code>-<N>`
# carries; when that project shares <project>'s checkout. Else <project>.
project_credit() {
  local p="" dir
  case "$2" in board:*) p="${2#board:}"; p="${p%%:*}" ;; esac
  [ -n "$p" ] || [ -z "$3" ] || p="$(project_of_code "${3%-*}")"
  if [ -n "$p" ] && [ "$p" != "$1" ] && p="$(project_resolve "$p")" &&
    dir="$(project_repo_path "$1")" && [ -n "$dir" ] && [ "$(project_repo_path "$p")" = "$dir" ]; then
    printf '%s\n' "$p"
  else
    printf '%s\n' "$1"
  fi
}

# row_brief <row words> <body> -> the brief a row holds for the task <body>: the body whole, markers
# off (an unclosed one cut at its opener), less its first line when that line is the row's own
# words, so a one-line task adds no brief and a long title the row was cut from stays whole. The
# row is the task's one record (QUEUE.md); notes stores a brief line shaped like a task escaped, so
# a checklist in it is never a child row.
row_brief() {
  local body first rest
  body="$(sed -E 's/<!--[^>]*-->//g; s/<!--.*$//; s/^.*-->//' <<<"$2")"
  first="$(head -1 <<<"$body")" rest="$(tail -n +2 <<<"$body")"
  if [ "$(bare_words <<<"$first")" = "$(bare_words <<<"$1")" ]; then printf '%s' "$rest"; else printf '%s' "$body"; fi
}

# file_story <project> <title> <priority> <epic> <want> <body> [<keep>] [<gates>] [<tags>] [<item>] -> "<board><TAB><profile><TAB><id>" of the story row
# the item closes on merge, or nothing, or `gated` when the board's intake gate or daily cap (the setting intake.daily_cap, QUEUE.md "Admission")
# refused the row: a plan's phase or a follow-up past the cap files no row, and its caller files no item either. An item not promoted from the board is still a story on its
# project's agent board, so a task shows under its feature the moment it is added: one `[/]` row
# through `notes ptask` (the rows' one writer), `#of/<epic>` when the item names an epic of this
# project (--epic, or its plan's `epic:` line), else the standing epic of its area's system, which
# `notes ptask` links, at the item's priority, on the board aq_project_board names, with no size: the
# machine load the item runs at was no estimate, so the nightly `agentctl-inbox-triage --backlog --size`
# scores the row. The row is started, so dispatch never promotes it a second time. An open
# row with the same text is linked instead of written twice, and a --repeat add brings its brief,
# priority and tags up to date. A project with no lab sheet or no row
# code files nothing, and a failed write never stops the add. The row is the task: the item's
# <body> is its brief (row_brief), and the item keeps a snapshot of it beside the run.
# A plan phase runs on the rows it takes (AQ_ITEM_TAKES) and files no stand-in for them (ar-6672).
# <want> is the channel of a human's want, or empty: the notes writer then stamps #requested.
# An empty <priority> files the row untagged: a machine filer's, judged by the priority rubric.
# <keep> non-empty files the row un-started (an add over the cap, see overflow_row). <gates>, board gate
# tags with no #, go on the row it files, and onto an open twin it links (gate_row). <tags>, the item's,
# add `interrupt` to those when they hold it (interrupt_tag), so an open twin joins too.
# Who files it, for `notes ptask add --origin`: a plan's phases (AQ_ITEM_PLAN) and the row of work already
# on the ledger (<keep> empty and AQ_STORY_OWED, see story_owed) name their origin, which passes the
# daily cap, since neither is new work. Any other row names no origin, and the daily cap holds it like
# any agent row (the human, 2026-11-29: reconcile_epics filed 7 queued verify rows past cap 0). Either
# way notes files it only from the human, a hand session or an ingest runner (its unit): a queue item's
# or any other runner's row goes to the outbox (exit 4) and the item is queued with no row.
# A kept row from a queue item or runner is its follow-up: notes sends
# it to the outbox (exit 4), and this prints `inbox` instead of a row; from a session the human opened,
# notes checks it first and a shortlist of similar rows (exit 5) is reported on stderr, with no row, and an
# item's own row (<keep> empty) prints `similar`, which cmd_add refuses; cmd_add's --checked ids
# (AQ_ADD_CHECKED) go to notes as the ones the session read. `--origin agent-queue` is notes-cli's
# ORIGIN_STORY (ingest.rs): the ingest record marks the row a story, which `notes log --steps` leaves
# out of backlog intake; a want or a plan phase is intake, so its row keeps its own origin.
# story_owed <running> <from>: prints 1 when an add continues work already on the ledger, so its story
# row names agent-queue (file_story) and the daily cap passes it: a --running record, agent-land's
# merge-owed steps (kind land: deploy, after-merge), dispatch's validate or adopt of a PR
# already open. Nothing else: new work waits for the cap like any row (an add the board holds, a
# release promotion or a shepherd red, files a kept row, which names no origin either way).
story_owed() {
  [ -n "$1" ] || caller_land || case "$2" in auto:validate | auto:adopt) ;; *) return 0 ;; esac
  echo 1
}

# story_overlap <notes add output> -> `overlaps<TAB><slug>` for the live item notes reported the row is like
# (`overlaps <slug> (...)`, ar-7421), when the add asked for it (AQ_OVERLAP_OUT: add_story reads the line).
story_overlap() {
  local ov
  [ -n "${AQ_OVERLAP_OUT:-}" ] || return 0
  ov="$(sed -n '/^overlaps [^ ]* /{s/^overlaps \([^ ]*\) .*/\1/p;q;}' <<<"$1")"
  [ -z "$ov" ] || printf 'overlaps\t%s\n' "$ov"
}

file_story() {
  local project text="$2" prio="$3" of="" lab code row out rc=0 id brief detail=() want=() origin=() keep="${7:-}" gates="${8:-}" g gt="" untouched="" rt=() tg=() checked=() tk=() tp
  ! interrupt_tag "${9:-}" || gates+="${gates:+ }interrupt"
  for g in $gates; do gt+=" #$g"; done
  [ -z "${5:-}" ] || want=(--want "$5")
  [ -n "$keep" ] || [ -z "${AQ_ADD_CHECKED:-}" ] || checked=("--checked=$AQ_ADD_CHECKED")
  if [ -n "${5:-}" ]; then :
  elif [ -n "${AQ_ITEM_PLAN:-}" ]; then origin=(--origin plan)
  elif [ -z "$keep" ] && [ -n "${AQ_STORY_OWED:-}" ]; then origin=(--origin agent-queue); fi
  [ -f "$AQ_MAP" ] || return 0
  IFS=$'\t' read -r project lab code < <(aq_project_board "$1")
  [ -n "$lab" ] && [ -n "$code" ] || return 0
  command -v notes >/dev/null || { echo "agent-queue: no story row filed: no notes on PATH" >&2; return 0; }
  # A plan phase runs on the rows it takes and files no stand-in (ar-6672): a `#takes/<id>` row beside the
  # taken one was a second copy of the same work, which nothing read and dispatch could pick as well (96
  # copies in one reconcile pass, 2026-11-29). It runs on the first taken row that is open and that no live
  # item runs, on whichever board it lives; that row keeps its own brief, as a linked twin does (ar-2943),
  # and takes the phase's gates, so a held phase still waits on the board. Each other open taken row waits
  # on it (#after/<that row>), so dispatch never picks it beside the phase, and the phase's landing closes
  # it (agent-land --plan --phase, phase_takes). A closed taken row adds nothing; a phase with no open row
  # to take files its own row, like a phase that takes none.
  read -ra tk <<<"${AQ_ITEM_TAKES:-}"
  if [ "${#tk[@]}" -gt 0 ]; then
    local tb take="" tlab tproj rp rl rc2 rest=() r
    tb="$(notes board --json 2>/dev/null | jq -r --args '. as $b | $ARGS.positional[] | . as $id
      | select(test("^[a-z0-9]+-[0-9]+$")) | first($b.rows[]? | select(.id == $id and .state == "open")) | "\(.id)\t\(.project)"' "${tk[@]}" 2>/dev/null)" || tb=""
    while IFS=$'\t' read -r r tp; do
      [ -n "$r" ] || continue
      IFS=$'\t' read -r rp rl rc2 < <(aq_project_board "$tp")
      [ -n "$rl" ] && [ -z "$(live_owner row "$rp:$r" 2>/dev/null)" ] || continue
      if [ -z "$take" ]; then take=$r tproj=$rp tlab=$rl; else rest+=("$rl:$rp:$r"); fi
    done <<<"$tb"
    if [ -n "$take" ]; then
      if [ -n "$gates" ] && ! gate_row "$tproj:$take" "$tlab" agent $gates; then
        echo "agent-queue: taken row $take did not take its gates ($gates); add them by hand: $GATE_HINT" >&2
        return 0
      fi
      [ -n "$keep" ] || notes --profile "$tlab" ptask "$tproj" --agent start "$take" >/dev/null 2>&1 ||
        echo "agent-queue: taken row $take on $tproj could not be started" >&2
      for r in ${rest[@]+"${rest[@]}"}; do
        IFS=: read -r rl rp rc2 <<<"$r"
        gate_row "$rp:$rc2" "$rl" agent "after/$take" ||
          echo "agent-queue: taken row $rc2 on $rp did not take #after/$take, so dispatch may pick it beside the phase: $GATE_HINT" >&2
      done
      printf '%s\t%s\t%s\n' "$tproj" "$tlab" "$take"
      return 0
    fi
  fi
  [ "${4%-*}" = "$code" ] && of=" #of/$4"
  # The row's words: no markers or #tags of the task's own. The board refuses untyped text, so the
  # row is `notes`'s typed form of them, cut to the board's 80.
  text="$(bare_words <<<"$text")"
  [ -n "$text" ] || return 0
  row="$(notes --profile "$lab" ptask "$project" --agent propose -- "$text" 2>&1)" ||
    { echo "agent-queue: no story row filed on $project: ${row##*$'\n'}" >&2; return 0; }
  # `--detail=`: a brief that opens with a dash is its value. The last is exactly `item: <slug>`, which triage reads to set the item's row: when the outbox takes the row (exit 4).
  brief="$(row_brief "$row" "${6:-}")"
  detail=(${brief:+"--detail=$brief"} ${10:+"--detail=item: ${10}"})
  out="$(AQ_OVERLAP_SELF="${10:-}" AQ_OVERLAP_PLAN="${AQ_ITEM_PLAN:-}" notes --profile "$lab" ptask "$project" --agent add "${detail[@]}" "${want[@]}" "${origin[@]}" "${checked[@]}" -- "$row${prio:+ #$prio}$of$gt" 2>&1)" || rc=$?
  id="$(notes row id <<<"$out")"; id=${id%%$'\n'*}; story_overlap "$out"
  case "$rc" in
    4) if [ -n "$keep" ]; then printf 'inbox\n'
       elif [ -n "${5:-}" ]; then echo "agent-queue: no story row filed on $project: a session's want goes to the outbox for triage, so the item has no row" >&2
       else echo "agent-queue: no story row filed on $project: new work from a queue item or runner goes to the outbox for triage, so the item has no row" >&2; fi
       return 0 ;;
    5) printf '%s\n' "$out" >&2
       [ -n "$keep" ] || { printf 'similar\n'; return 0; }
       echo "agent-queue: no story row filed on $project: notes lists similar open rows (above); start the one that is this work with $(promote_cmd "$project" "<id>"), or file it with notes ptask $project --agent add --checked <their ids>" >&2
       return 0 ;;
    0) [ -n "$id" ] || { echo "agent-queue: story row on $project has no id, not linked: ${out##*$'\n'}" >&2; return 0; }
       [ -n "$keep" ] || notes --profile "$lab" ptask "$project" --agent start "$id" >/dev/null 2>&1 ||
         echo "agent-queue: story row $id on $project could not be started" >&2 ;;
    3) [ -n "$id" ] || { echo "agent-queue: no story row filed: ${out##*$'\n'}" >&2; return 0; }
       # The twin is open: start it unless a live item already did, or the row is left on the board.
       ! grep -q ': - \[ \] ' <<<"$out" || untouched=1
       if [ -z "$keep" ] && [ -n "$untouched" ]; then notes --profile "$lab" ptask "$project" --agent start "$id" >/dev/null 2>&1; fi
       # shellcheck disable=SC2086 # gates is a space-separated list of tags
       [ -z "$gates" ] || gate_row "$project:$id" "$lab" agent $gates ||
         { echo "agent-queue: the open row $id on $project did not take its gates, so nothing was filed: $GATE_HINT" >&2; return 0; }
       # A --repeat add (AQ_ADD_REPEAT, which cmd_add sets) is new work under its slug, so a twin no
       # item had started takes the add's brief, priority and tags: kept as it was, the nightly
       # docs-cleanup pass of 11-22 landed on its 11-13 twin ar-2163 with the stale brief, no high and
       # no cleanup tag (ar-5138). A started twin keeps its brief, since its session already has it
       # (as retask refuses). A tag a hashtag cannot carry (cause:, ask:) stays on the item alone. A
       # session's add leaves the twin as it is, as add_row_prio does: its "low" would demote the
       # human's #urgent row, and its words would replace the human's brief (ar-2943).
       if [ -n "${AQ_ADD_REPEAT-}" ] && [ -n "$untouched" ] && ! caller_in_session; then
         [ -z "$brief" ] || notes --profile "$lab" ptask "$project" --agent edit "$id" "--brief=$brief" >/dev/null 2>&1 ||
           echo "agent-queue: the open row $id on $project kept its old brief: rewrite it with notes --profile $lab ptask $project --agent edit $id --brief=<the task>" >&2
         [ -z "$prio" ] || rt+=("$prio")
         read -ra tg <<<"${9:-}" # no glob: a tag is never a path
         for g in "${tg[@]}"; do g="${g#\#}"; [[ ! "$g" =~ ^[A-Za-z0-9][A-Za-z0-9_/-]*$ ]] || rt+=("$g"); done
         [ "${#rt[@]}" = 0 ] || gate_row "$project:$id" "$lab" agent "${rt[@]}" ||
           echo "agent-queue: the open row $id on $project kept its old priority and tags: $GATE_HINT" >&2
       fi ;;
    6) # The board's intake gate or its daily cap (notes EXIT_GATED): nothing was written, and the reason is the last line.
       echo "agent-queue: no story row filed on $project: ${out##*$'\n'}" >&2; printf 'gated\n'; return 0 ;;
    *) echo "agent-queue: no story row filed on $project: ${out##*$'\n'}" >&2; return 0 ;;
  esac
  printf '%s\t%s\t%s\n' "$project" "$lab" "$id"
}

# live_owner <kind> <value> [<self slug>] -> the active items that own <value>, one `<slug><TAB><state><TAB><session>`
# a line (none when it is free), <self slug> not counted. The one reader of the queue for "who has this
# already", read once under whatever lock the caller holds; each caller decides what an owner means (warn,
# refuse, keep). Kinds, by value:
#   area  <project>:<area>      another item of the project on the same `area:`
#   cause cause:<id>            a `cause:` tag; a later phase of AQ_ITEM_PLAN (add --plan) is the same work
#   row   <board>:<row id>      the row it works (`row:`) or takes (`takes:`)
#   pr    <owner>/<repo>#<N>    a PR in its `pr:` or `open_pr:`; a `validate` item reviews its author's PR and owns none
#   plan  <file>[#<phase>]      an item of the plan (its `plan:` field, or a task naming the file); with a phase, the item
#         holding that phase: `phases:` of its `plan:`, else its task's first line ("P4 of <plan>", "Plan: <plan> phase 4")
# Exits LOCK_BUSY's rc, else 1, with nothing printed, when the queue could not be read: a reader that fails reads no owners.
live_owner() {
  local rows
  rows="$(collect_rows $ACTIVE)" || return $?
  jq -r --arg k "$1" --arg v "$2" --arg s "${3:-}" --arg own "${AQ_ITEM_PLAN:-}" "$PLAN_ITEMS_JQ"'
    def words($f): ($f // "") | ascii_downcase | split("[ ,]+"; null) | map(select(. != ""));
    def tagged($t): ((" " + (.tags // "") + " ") | contains(" " + $t + " "));
    def holds_phase($file; $n): ($file | split("/") | last | ascii_downcase | gsub("[.]"; "\\.")) as $b
      | if (.plan // "") != "" then (words(.phases) | index($n)) != null and names_plan($file)
        else ((.task // "") | split("\n")[0] | ascii_downcase
          | test("^(phase |p)" + $n + " of (the plan )?(\\S*/)?" + $b + "([.,;:) ]|$)|plan: (\\S*/)?" + $b + " phase p?" + $n + "\\b")) end;
    ($v | ascii_downcase) as $lv
    | ($v | split("#")) as $hash
    | ($v | index(":") // 0) as $i
    | .[] | select(.slug != $s)
    | select(
        if $k == "area" then
          (.project | ascii_downcase) == $lv[:$i] and ((.area // "") | ascii_downcase) == $lv[$i + 1:]
        elif $k == "cause" then
          tagged($v) and ($own == "" or (names_plan($own) | not))
        elif $k == "row" then .row == $v or (words(.takes) | index($lv)) != null
        elif $k == "pr" then
          (words(.pr) + words(.open_pr) | index($lv)) != null and (tagged("validate") | not)
        elif $k == "plan" then
          names_plan($hash[0]) and ($hash[1] == null or holds_phase($hash[0]; $hash[1]))
        else error("live_owner: no kind " + $k) end)
    | "\(.slug)\t\(.state)\t\(.session // "")"' <<<"$rows"
}

# cmd_overlaps [--self <slug>]... <row id>... -> `<id><TAB><slug><TAB><state><TAB><sessions>` for each row id an
# active item works (`row:`, any board) or takes (`takes:`): what `notes ptask add` asks of the rows a new row is
# like, to report the overlap (notes project_tasks/overlap.rs, ar-7421). Never an overlap: a --self item or
# AQ_OVERLAP_SELF (the item filing, file_story), and any item of their plan or of AQ_OVERLAP_PLAN (the plan of an
# add --plan phase filing, which file_story passes on, as this process unsets AQ_ITEM_PLAN): one plan's phases
# share words by design. Reads only; a queue it cannot read exits non-zero, which notes warns on.
cmd_overlaps() {
  local self=() rows
  while [ $# -gt 0 ]; do
    case "$1" in
      --self) [ -n "${2-}" ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."; self+=("$2"); shift 2 ;;
      *) break ;;
    esac
  done
  [ $# -gt 0 ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."
  [ -z "${AQ_OVERLAP_SELF:-}" ] || self+=("$AQ_OVERLAP_SELF")
  rows="$(collect_rows $ACTIVE)" || return $?
  jq -r --arg self "${self[*]-}" --arg own "${AQ_OVERLAP_PLAN:-}" "$PLAN_ITEMS_JQ"'
    def words($f): ($f // "") | ascii_downcase | split("[ ,]+"; null) | map(select(. != ""));
    def is($id): . == $id or endswith(":" + $id);
    . as $all
    | ($self | split(" ") | map(select(. != ""))) as $me
    | ([$all[] | select(.slug as $s | $me | index($s)) | .plan // empty | select(. != "")]
       + (if $own == "" then [] else [$own] end)) as $plans
    | $ARGS.positional[] as $id
    | $all[]
    | select((.slug as $s | $me | index($s)) | not)
    | select(. as $it | [$plans[] | . as $p | $it | names_plan($p)] | any | not)
    | select(((.row // "") | is($id)) or (words(.takes) | any(is($id))))
    | "\($id)\t\(.slug)\t\(.state)\t\(.sessions // "")"' --args "$@" <<<"$rows"
}

# area_held <project> <area> [<slug>] -- warn when another active item of the project already holds the area.
# Dispatch never picks a row on a held area (fleet-dispatch queue_areas); a start by hand (add --running, a
# session's own claim) is the human's call, so it is told who holds it and goes ahead.
area_held() {
  local owners held='' s st se
  [ -n "$2" ] || return 0
  owners="$(live_owner area "$1:$2" "${3:-}")" ||
    { echo "agent-queue: could not check the queue for another item on area $2" >&2; return 0; }
  while IFS=$'\t' read -r s st se; do
    [ -z "$s" ] || held+="${held:+, }$s ($st${se:+ in $se})"
  done <<<"$owners"
  [ -z "$held" ] || echo "agent-queue: area $2 on $1 is already held by $held; dispatch starts no second session there, so check this is not the same work" >&2
}

# cause_owner <tags> [slug]: refuses when a live item other than <slug> already carries one of <tags>'
# `cause:`, so one red has one owner: triage's red fixes, fix-red's hand-queued ones and a session's
# own claim all come through add, and set and reopen check it too. A later phase of the same plan
# (AQ_ITEM_PLAN, add --plan) is the same work. Under the lock, so two filers cannot both pass.
# gate: aq-cause-owner
cause_owner() {
  local c own
  [[ " $1 " == *" cause:"?* ]] || return 0
  for c in $1; do
    [[ "$c" == cause:?* ]] || continue
    own="$(live_owner cause "$c" "${2:-}")" || die "could not check the queue for an item that owns a cause:"
    own="${own%%$'\t'*}"
    [ -z "$own" ] || die "$c is already owned by $own: work it there, or take it over with agent-queue claim $own"
  done
}

# pr_twin <slug> <owner/repo#N>...: refuses when a live item other than <slug> already records one of the
# PRs (pr:, open_pr:), as cause_owner refuses a second owner of a red: two sessions on one PR checked it
# five times while a third fixed it (#2539, 2026-11-18). A validate item reviews its author's PR, so it is
# neither refused nor an owner (live_owner).
pr_twin() {
  local s="$1" ref own
  shift
  for ref in "$@"; do
    [[ "$ref" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || continue
    own="$(live_owner pr "$ref" "$s")" || die "could not check the queue for an item on $ref"
    own="${own%%$'\t'*}"
    [ -z "$own" ] || die "$ref is already recorded by $own: work it there, or take it over with agent-queue claim $own"
  done
}

# plan_phase_owner <slug> <plan file> <phase>...: refuses when a live item other than <slug> or the calling
# session's own item already holds one of the phases (live_owner plan), whatever its slug: ar-3247 was
# queued as a plan's P4 while ar-3228 built it under a row's slug, and both ran (2026-11-18).
plan_phase_owner() {
  local s="$1" file="$2" ph own
  shift 2
  [ -n "$file" ] || return 0
  for ph in "$@"; do
    [[ "$ph" =~ ^[0-9]+$ ]] || continue
    own="$(live_owner plan "$file#$ph" "$s")" || die "could not check the queue for an item on phase $ph of $file"
    own="$(awk -F'\t' -v me="${AGENT_QUEUE_ITEM:-}" '$1 != me { print $1; exit }' <<<"$own")"
    [ -z "$own" ] || die "phase $ph of $file is already held by $own: work it there, or take it over with agent-queue claim $own"
  done
}

# task_plan_phase <first line of a task> -> "<plan file>\t<phase>" when it opens "P6 of <plan>" or "Phase 6 of the
# plan <plan>", or carries "Plan: <plan> phase P3" (plan_landed reads the same two forms of a done item), else rc 1.
task_plan_phase() {
  local re1='^(Phase |P)([0-9]+) of (the plan )?([^[:space:]]+\.md)([.,;:) ]|$)' re2='Plan: ([^[:space:]]+\.md) phase P?([0-9]+)'
  if [[ "$1" =~ $re1 ]]; then printf '%s\t%s\n' "${BASH_REMATCH[4]}" "${BASH_REMATCH[2]}"
  elif [[ "$1" =~ $re2 ]]; then printf '%s\t%s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
  else return 1; fi
}

# board_row_owner <from> -- a promote's add (`--from board:<project>:<id>`) is refused, exit AQ_EX_OWNED, when another
# live item already works or takes that row, as --row (link_row) and --takes are: one row, one live item.
board_row_owner() {
  local own
  case "$1" in board:?*:?*) ;; *) return 0 ;; esac
  own="$(live_owner row "${1#board:}")" || die "could not check the queue for an item on row ${1##*:}"
  own="${own%%$'\t'*}"
  [ -z "$own" ] || { echo "agent-queue: row ${1##*:}: $own already works that row; its landing closes it" >&2; exit "$AQ_EX_OWNED"; }
}

# plan_flags_ok <task words> <want> <row> <pr> <mode> <running>: the flags `add --plan` refuses, each one naming a
# single item's work or a human's channel, which a plan's agent-made phases carry on their own.
plan_flags_ok() {
  [ "$1" -eq 0 ] || die "--plan writes its own tasks; pass no task with it"
  [ -z "$2" ] || die "--want names a human's channel; --plan items are agent-made and carry none"
  [ -z "$3" ] || die "--row links one item; a plan's phases each file a story under its epic: line"
  [ -z "$4" ] || die "--pr names the PR one item works; a plan's phases each record their own"
  [ "$5" = oneshot ] && [ -z "$6" ] || die "--plan items are queued oneshot items: no --mode plan or --running"
}

# add_owners <slug> <tags> <pr> <text> <from>: the owner checks of an add, under the lock: a red's cause, the PR it
# names (--pr), the plan phase its first line names, and the board row a promote names (board_row_owner). A --plan
# phase (AQ_ITEM_PLAN) was checked as a whole by add_plan; a validate item owns no PR.
add_owners() {
  local plan ph
  cause_owner "$2"
  board_row_owner "${5-}"
  [[ " $2 " == *" validate "* ]] || [ -z "$3" ] || pr_twin "$1" "$3"
  [ -n "${AQ_ITEM_PLAN:-}" ] || ! IFS=$'\t' read -r plan ph < <(task_plan_phase "$(head -1 <<<"$4")") || plan_phase_owner "$1" "$plan" "$ph"
}

# link_row <id> <project> -> "<board><TAB><profile><TAB><id>" of an open row on the project's agent board, started
# now, for an item that works a row already filed. Refused when the project has no board, the row is
# not open there, or a live item already names it (two items cannot both close one row). `from:` stays
# the item's origin: a board origin also means dispatch's presence gate and the judge's picks.
link_row() {
  local id="$1" project lab code taken out
  IFS=$'\t' read -r project lab code < <(aq_project_board "$2")
  [ -n "$lab" ] && [ -n "$code" ] || die "--row $id: $2 has no agent board (no lab or code in $AQ_MAP, nor a board key naming one)"
  taken="$(live_owner row "$project:$id")" || die "--row $id: could not check the queue for an item on that row"
  taken="${taken%%$'\t'*}"
  [ -z "$taken" ] || die "--row $id: $taken already works that row; to take it over: agent-queue claim $taken"
  command -v notes >/dev/null || die "--row $id: no notes on PATH"
  out="$(notes --profile "$lab" ptask "$project" --agent start "$id" 2>&1)" ||
    die "--row $id: not an open row on the $project agent board: ${out##*$'\n'}"
  printf '%s\t%s\t%s\n' "$project" "$lab" "$id"
}

# brief_to_row <project> <profile> <id> <task> -- an item linked to a row already filed (link_row) carries
# its task onto that row: each line of its brief (row_brief) the row's details lack goes on as a detail
# line, after the row's own. Why: the row is the task's record, and a plain return un-starts it with
# nothing else kept, so an item's longer task was lost (ar-3159). A failed read or write warns; the add goes on.
brief_to_row() {
  local feed words brief line out
  local -a add=()
  feed="$(notes board --json --id "$3" 2>/dev/null | jq -c --arg p "$1" --arg k "$3" \
    'first(.rows[]? | select(.project == $p and .id == $k and (.state == "open" or .state == "doing"))) // empty' 2>/dev/null)"
  [ -n "$feed" ] || { echo "agent-queue: row $3 on $1 was not read, so the item's task is not on it" >&2; return 0; }
  words="$(jq -r .text <<<"$feed")"
  brief="$(row_brief "$words" "$4")"
  while IFS= read -r line; do
    [ -n "${line//[[:space:]]/}" ] || continue
    jq -e --arg l "$line" 'any((.details // [])[]; . == $l)' <<<"$feed" >/dev/null || add+=("--detail=$line")
  done <<<"$brief"
  [ ${#add[@]} -gt 0 ] || return 0
  out="$(notes ${2:+--profile "$2"} ptask "$1" --agent edit "$3" "${add[@]}" 2>&1)" ||
    echo "agent-queue: row $3 on $1 did not take the item's task: ${out##*$'\n'}" >&2
}

# named_row <title> -> the one row id (`ucp-134`) the title names as its subject, else nothing and
# rc 1: none, or two that differ. A subject is the first word (`ucp-134: ...`) or one id in brackets
# that ends the title (`... (ucp-134)`, `... [ucp-134].`); an id in the sentence (`after ar-40 lands`,
# `beside (ar-40) and more`) only mentions a row (ar-5461), and a first word followed by a phase (`ucp-2145 P3: ...`)
# names one phase of that row's plan, not the row (ar-6522). fleet-bench board_links `subject` is the same rule, and
# its orphan count also skips an epic subject, which closes on its leaves.
# An item added for a row already filed then works that row (link_row, when it is open and no live
# item has it) instead of filing a second one beside it, so the row the human reads closes when
# the work lands (ucp-134 stayed open after its epic shipped, 2026-11-04). cmd_add_one skips it for a plan
# phase (AQ_ITEM_PLAN): its title leads with the phase name, so an id the name starts with is no row it works.
named_row() {
  local ids
  ids="$({ grep -viE '^[[:space:]]*[a-z]{2,4}-[0-9]+[[:space:]]+p[0-9]+:' <<<"$1" | grep -oiE '^[[:space:]]*[a-z]{2,4}-[0-9]+([:[:space:]]|$)'; grep -oiE '[([][a-z]{2,4}-[0-9]+[])][[:space:].]*$' <<<"$1"; } |
    tr -cd 'A-Za-z0-9\n-' | tr 'A-Z' 'a-z' | sort -u)"
  [ -n "$ids" ] && [ "$(grep -c . <<<"$ids")" = 1 ] && printf '%s\n' "$ids"
}

# prior_story <slug> <project> -> "<board><TAB><profile><TAB><id>" of the row this slug's last item recorded,
# when that row is still open on this project's board (started now if it was not), else nothing. A re-queue
# keeps its row by its id, not by its words: on 2026-11-06 two re-queued trader phases got second rows
# (tr-76, tr-77) because the first ones were written before rows were typed, so no text matched.
prior_story() {
  local f row prof board
  f="$(latest_done "$1")"; [ -n "$f" ] || return 0
  row="$(item_row "$f")"; prof="$(fm_get "$f" profile)"
  board="$(aq_project_board "$2" | cut -f1)"
  [ "${row%%:*}" = "$board" ] && [ -n "$prof" ] && command -v notes >/dev/null || return 0
  notes --profile "$prof" ptask "$board" --agent start "${row#*:}" >/dev/null 2>&1 || return 0
  printf '%s\t%s\t%s\n' "$board" "$prof" "${row#*:}"
}

# --- verbs ---
# add_priority <priority> <named> <plan> <tags> <from> -> the priority an add files at. <named> is
# non-empty when the caller named one (or adds --running, --want, --dry-run, --check). The high default
# is the human's add by hand. A session decides: high is for what blocks a release or a red on main,
# and a default high from sessions made most of the queue high (ar-2943). A session's plan is
# agent-authored, so its phases are next in line (high) at most; urgent stays for the human's own add
# (no session around it), a red, and dispatch's promote of a row (the row is the source), and a phase
# that takes an urgent row still rises to it (plan_takes_rank). 63 of 85 urgent items in 3 days were
# session plan phases that inherited urgent (ar-4349).
add_priority() {
  local session=""
  ! caller_in_session || session=1
  # A machine filer's plan (--from auto:*) names none: its phases go at normal, so a session that runs
  # the filer, or a dispatch pass that inherited AGENT_QUEUE_ITEM, is not refused for it.
  local filer_plan=''
  [ -z "$3" ] || [[ "$5" != auto:?* ]] || filer_plan=1
  [ -n "$2" ] || [ -z "$session" ] || [ -n "$filer_plan" ] ||
    die "a session's add passes --priority: urgent for what the human needs now, high when it blocks a release or a red on main, normal for real work in its turn, low for upkeep or cleanup"
  if [ -n "$3" ] && [ "$1" = urgent ] && [ -n "$session" ] && [[ " $4 " != *" red "* && "$5" != board:* ]]; then
    echo "agent-queue: a session's plan queues at high at most; urgent is the human's own add or a red" >&2
    echo high
  elif [ -n "$filer_plan" ] && [ -z "$2" ]; then
    echo normal
  else
    echo "$1"
  fi
}

# board_row_priority <project> <id> <default> -> the open row's priority as the feed reads it (an untagged
# row is normal, fleet-dispatch row_priority), or <default> when notes cannot say.
board_row_priority() {
  local p
  p="$(notes board --json --id "$2" 2>/dev/null | jq -r --arg p "$1" --arg k "$2" \
    'first(.rows[]? | select(.project == $p and .id == $k and (.state == "open" or .state == "doing")) | .priority // empty) // empty' 2>/dev/null)"
  if prio_valid "$p"; then echo "$p"; else echo "$3"; fi
}

# add_row_prio <file> <priority> -- a row filed before this add (--running --row, its title's row, a re-queue's
# row) takes the --priority the human's own add named, since the order reads the row (row_prios); a
# story row was filed at it already. A session's add leaves a linked row as it is: every session names
# a priority (ar-2943), and its "low" would demote the human's #urgent row. It retags with bump.
add_row_prio() {
  ! caller_in_session || return 0
  row_prio_write "$1" "$2"
}

# landing_after <item slug> <text> -> the blockers of <slug>'s own `after:` that would hold a new add, when
# <text> says land and the item has a PR recorded (pr: or open_pr:, landing.md sets it first): the add is
# that item's landing. A landing follow-up its session files without --after carries no trigger, so triage
# files it #low, which ranks last (before ar-4626 the sweep put it on a backlog tier no pass took: ucp-2567, 2568
# and 2569 sat there for 11 hours, 2026-11-21, ar-4451). Gated on what its item waited on, it is pinned
# (gate_open) and pull-after starts it when that blocker closes ok. A blocker that closed or died is no
# gate; one with an open PR still is, since a landing is no plan phase (stack_dependent). Nothing for any other follow-up.
landing_after() {
  local f s out=''
  [ -n "$1" ] && ! caller_pull || return 0
  f="$(find_item "$1")" && [ -n "$f" ] || return 0
  [ -n "$(fm_get "$f" pr)$(fm_get "$f" open_pr)" ] || return 0
  [[ "$2" =~ (^|[^A-Za-z])[Ll]and(ing)?([^A-Za-z]|$) ]] || return 0
  for s in $(word_list "$(fm_get "$f" after)"); do
    after_status "$s"
    [ -n "$AST" ] || out+="${out:+ }$s"
  done
  printf '%s' "$out"
}

# add_item_text -> the item file cmd_add writes, from its locals.
add_item_text() {
  printf 'slug: %s\nproject: %s\nmode: %s\npriority: %s\nweight: %s\n' "$slug" "$project" "$mode" "$priority" "$weight"
  [ -z "$job_run" ] || printf 'run: %s\n' "$job_run"
  [ -n "$title" ] && printf 'title: %s\n' "$title"
  [ -n "$ctype" ] && printf 'type: %s\narea: %s\n' "$ctype" "$carea"
  [ -n "$tags" ] && printf 'tags: %s\n' "$tags"
  [ -n "$after" ] && printf 'after: %s\n' "$after"
  [ -n "${overlap-}" ] && printf 'overlaps: %s\n' "$overlap"
  [ -n "$pr" ] && printf 'pr: %s\n' "$pr"
  [ -n "${AQ_ITEM_PLAN:-}" ] && printf 'plan: %s\nphases: %s\n' "$AQ_ITEM_PLAN" "$AQ_ITEM_PHASES"
  [ -n "${AQ_ITEM_PLAN:-}" ] && [ -n "${AQ_ITEM_PHASE_KEYS:-}" ] && printf 'phase_keys: %s\n' "$AQ_ITEM_PHASE_KEYS"
  printf 'from: %s\nagent: %s\nqueued: %s\n' "$from" "$agent" "$now"
  [ -n "$running" ] && printf 'started: %s\n' "$now"
  [ -n "$session" ] && printf 'session: %s\n' "$session"
  [ -n "$window" ] && printf 'window: %s\n' "$window"
  [ -n "$host" ] && printf 'host: %s\n' "$host"
  [ -n "$sid" ] && printf 'sessions: %s\naccount: %s\n' "$sid" "$(claude_account)"
  [ -n "$story" ] && printf 'row: %s:%s\nlane: agent\nprofile: %s\n' "$sboard" "$srow" "$sprof"
  [ -n "$takes" ] && printf 'takes: %s\n' "$takes"
  printf -- '---\n%s\n' "$text"
}

# add_parse_args <args>: cmd_add's options and task words, into its locals.
add_parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --project) project="${2:?}"; shift 2 ;;
      --mode) mode="${2:?}"; shift 2 ;;
      --run) job_run="$(oneline "${2:?}")"; shift 2 ;;
      --priority) priority="${2:?}"; priority_given=1; shift 2 ;;
      --weight) weight="${2:?}"; shift 2 ;;
      --tags) tags="$(word_list "${2:?}")"; shift 2 ;;
      --after) after="$after ${2:?}"; shift 2 ;;
      --from) from="${2:?}"; from_given=1; shift 2 ;;
      --agent) agent="${2:?}"; shift 2 ;;
      --slug) slug="${2:?}"; shift 2 ;;
      --title) title="$(oneline "${2:?}")"; shift 2 ;;
      --epic) epic="${2:?}"; shift 2 ;;
      --want) want="${2:?}"; ! caller_headless || die "--want names a human's channel; a headless Claude run has no human at hand, so its add carries none"; shift 2 ;;
      --row) row="${2:?}"; shift 2 ;;
      --takes) takes="$takes ${2:?}"; shift 2 ;;
      --pr) pr="${2:?}"; [[ "$pr" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--pr is <owner>/<repo>#<N>, not $pr"; shift 2 ;;
      --checked) AQ_ADD_CHECKED="${AQ_ADD_CHECKED:+$AQ_ADD_CHECKED,}$(word_list "${2:?}" | tr ' ' ,)"; shift 2 ;;
      --running) running=1; shift ;;
      --session) session="${2:?}"; shift 2 ;;
      --plan) planf="${2:?}"; shift 2 ;;
      --dry-run|--check) dry=1; [ "$1" = --dry-run ] || check=1; shift ;;
      --repeat) repeat=1; shift ;;
      --) shift; task+=("$@"); break ;;
      -*) die "unknown option: $1" ;;
      *) task+=("$1"); shift ;;
    esac
  done
}

# add_plan_cmd: cmd_add --plan, reading its locals: the plan's open phases as queue items, from any caller.
add_plan_cmd() {
  plan_flags_ok "${#task[@]}" "$want" "$row" "$pr" "$mode" "$running"
  [ -z "$job_run" ] || die "--plan items are queued oneshot items: no --run"
  plan_check_markers "$planf" "$check"
  # --from board:<project>:<id> is dispatch's promote of a plan row filed before ar-5605 (its brief is
  # plan_row_task's): that row goes on the plan's `rows:` line (add_plan), which agent-land closes with
  # the last phase, so no phase item names it.
  local plan_row=''
  case "$from" in board:?*:?*) plan_row="${from##*:}" from=auto:plan-row ;; esac
  # The plan row is dispatch's to promote. Any caller's phases are queued (pull_ok): they chain by item
  # after:, which a board row cannot carry once it goes through intake, and each story row names its item.
  # No row stands for the whole plan. Why: 97 "run the open phases of plan X" rows sat beside their phase
  # rows or for plans nobody ran, and the ledger dropped 93 of them (ar-5605, plan delightful-leaf P4).
  if [ -z "$dry" ] && [ -n "$plan_row" ] && ! pull_ok "" "$from" "$from_given" && ! own_plan_item "$planf"; then
    echo "agent-queue: its row $plan_row is left where it is: dispatch promotes it" >&2; exit "$AQ_EX_HELD"
  fi
  AQ_ADMITTED=1 plan_add_waiting || return
  [ -n "$dry" ] || own_plan_pointer "$(realpath "$planf")"
}

# add_check_args: cmd_add's task text and every option checked, before anything is looked up or written.
add_check_args() {
  [ -z "$dry" ] || die "--dry-run and --check go with --plan"
  if [ "${#task[@]}" -gt 0 ]; then text="${task[*]}"; elif [ -z "$job_run" ] && [ ! -t 0 ]; then text="$(cat)"; fi
  # A row's `item: <slug>` detail (file_story) is for triage, naming the item that filed it: only a promote's brief (--from board:) drops it.
  case "$from" in board:*) text="$(sed -E '/^item: [a-z0-9][a-z0-9.-]*$/d' <<<"${text:-}")" ;; esac
  job_admit "$mode" "$job_run" "$running"
  [ -n "$(printf '%s' "${text:-}" | tr -d '[:space:]')" ] || die "no task: pass it as arguments or on stdin"
  prio_rank "$priority" >/dev/null || die "--priority is $PRIO_LIST, not $priority"
  case "$weight" in '' | heavy | light) ;; *) die "--weight is heavy or light, not $weight" ;; esac
  [ -z "$running" ] || [ -n "$from_given$want" ] || from="$(running_from)"
  case "$from" in human | session | shepherd | canary | trainee | research:?* | auto:?* | item:?* | ask:?* | board:?*:?*) ;; *) die "--from is human, session, shepherd, canary, trainee, research:<facet>, auto:<filer>, item:<slug>, ask:<id> or board:<project>:<key>, not $from" ;; esac
  case "$agent" in *[!a-z0-9-]* | '') die "--agent is one word, not $agent" ;; esac
  local row_id='^[a-z0-9]+-[0-9]+$'
  [ -z "$epic" ] || [[ "$epic" =~ $row_id ]] || die "--epic is a row id, <code>-<N>, not $epic"
  row_guard "$row" "$epic$want" "$from"
  row_door "$row" "$running" "$project"
  check_tags "$tags"
}

# add_resolve: the session, project, epic, weight and slug of an add, into cmd_add's locals.
add_resolve() {
  # A hand-started session records itself and its window, in a worktree session on any world.
  window='' host=''
  [ -z "$running" ] || [ -n "$session" ] || { IFS=$'\t' read -r session window < <(hand_start); host="$(hand_host "$session")"; }
  session="$(qualified "$session")" || exit 1
  [ -n "$project" ] || project="$(project_of_cwd)"
  [ -n "$project" ] || die "no --project, and this directory is not a repo project-map knows"
  resolved="$(project_resolve "$project")" || die "unknown project: $project (no checkout for it in $AQ_MAP)"
  [ -n "$epic" ] || epic="$(plan_epic "${AQ_ITEM_PLAN:-}")"
  project="$(project_credit "$resolved" "$from" "${row:-$epic}")"
  # A title naming one row (named_row) is linked at the story step, after admission, on the
  # board of the project that row's code credits; a link that fails keeps this project.
  named='' named_project=''
  if [ -z "$row$epic$want${AQ_ITEM_PLAN:-}" ] && named="$(named_row "${title:-$(head -1 <<<"$text")}")"; then
    named_project="$(project_credit "$resolved" "$from" "$named")"
  fi
  [ -n "$weight" ] || { weight_of "$project" "$mode" "${AQ_ITEM_PHASES:-}"; weight="$WEIGHT"; }
  slug_from_text=''
  [ -n "$slug" ] || slug_from_text=1
  slug="$(if [ -n "$slug" ]; then slugify "$slug" "$AQ_SLUG_MAX"; else slugify "$text"; fi)"
  [ -n "$slug" ] || die "could not derive a slug; pass --slug"
}

# add_admit: whether an add may be filed at all: its gates, the cap, room made for it, and its type and area.
add_admit() {
  # An add still waiting on its own after: items or hold tags (hold_for) is queued holding on them: dispatch
  # starts no held item (cmd_next), and admission counts none (admission_now), so the item needs no board
  # row to wait on (QUEUE.md "Admission"). A wait on a board row (--after <row-id>) has no form on an item,
  # so that add is filed as its row gated #after/<id> (add_board_hold). A --running record is already
  # started, so it waits on nothing: an --after it names must already have closed ok, or the add is refused
  # (ar-3260). Dispatch's pull of a board row (promote) judged that row's gates clear the moment before, so
  # none is read twice.
  if [ -n "$running" ] && [ -n "$after" ]; then
    check_after "$after" "$slug"
    start_gate "$slug" "$after" "" "start --running" "add it without --running, and it starts once that clears"
  fi
  if [ -z "$running" ] && { ! caller_pull || [[ "$from" != board:* ]]; }; then
    add_gates "$slug" "${after:-$(landing_after "$(caller_item)" "$text")}" "$tags"; after="$AFTER_ITEMS"
    job_keep_gates "$mode" "$running" "$from" "$from_given"
    # The board gates of an add that will be filed as its row are probed here, before the lock: pending_gates
    # runs rbw/gh/pr probes, which must not stall every queue reader (ar-5606).
    if [ -n "$AFTER_ROWS" ] || ! pull_ok "$running" "$from" "$from_given"; then board_gates "$slug" "$tags"; fi
  fi
  # Admission: every add that is not running or the board's own pull counts against the cap
  # (see admit); a queue item's session adding without --from is recorded as from the item.
  # What skips the cap is a row of admission.json (QUEUE.md "Admission"), read by id: no row, no skip.
  capped=1
  case "$from" in
    trainee) ! admission_exempt aq-cap-trainee || capped='' ;;
    canary) ! admission_exempt aq-cap-canary || capped='' ;;
    auto:epics) ! admission_exempt aq-cap-auto-epics || capped='' ;;
    auto:validate) ! admission_exempt aq-cap-auto-validate || capped='' ;;
  esac
  ! caller_land || ! admission_exempt aq-cap-land || capped=''
  # A hand start skips the cap only with no queue item between, as caller_at_hand reads it: a one-shot the
  # human started (origin hand) runs unattended, and its scripted promotes are a capped pull (ar-5767).
  ! caller_start || [ -n "$(caller_item)" ] || ! admission_exempt aq-cap-hand-start || capped=''
  [[ "$from" != board:* ]] || ! plan_phase_task "$text" || ! admission_exempt aq-cap-plan-phase || capped=''
  [ -z "$ADD_HOLD$AFTER_ROWS" ] || ! admission_exempt aq-cap-gated || capped=''
  [ -z "$running" ] || ! admission_exempt aq-cap-running || capped=''
  # A plan's phase goes in past the cap, as its board pull does: a phase held at the cap would leave the phases
  # after it nothing to wait on, since they chain by item after: (add_plan_queue).
  { [ -z "${AQ_ADMITTED:-}" ] && [ -z "${AQ_ITEM_PLAN:-}" ]; } || ! admission_exempt aq-cap-plan-add || capped=''
  [ "$mode" != job ] || ! admission_exempt aq-cap-job || capped=''
  [ -z "$capped" ] || [ -n "$from_given" ] || [ -z "$(caller_item)" ] || from="item:$(caller_item)"
  [ -z "$capped" ] || adm_held="$(admission_held)" || exit $?
  [ -z "$capped" ] || ! pull_ok "$running" "$from" "$from_given" || make_room "$priority" "$tags" "$slug"
  # `type(area): title` on the first line or --title, parsed by the grammar's one home before the lock (ar-5606).
  ctype='' carea='' ok=''
  if parsed="$(head -1 <<<"${title:-$text}" | notes row parse 2>/dev/null)" && [ -n "$parsed" ]; then
    IFS=$'\t' read -r ctype carea _ ok <<<"$parsed"
  else
    echo "agent-queue: notes row parse failed, so $slug is untyped (an old notes? notes-bootstrap --build-only)" >&2
  fi
  [ "$ok" = 1 ] || ctype='' carea=''
}

# add_hold: under the lock, the add checked again for a twin, held at a gate or the cap, and the item's state and session.
add_hold() {
  lock
  [ -z "$(find_item "$slug")" ] || die "already in the queue: $slug"
  add_owners "$slug" "$tags" "$pr" "$text" "$from"
  # Checked before slug is reused below: an explicit --slug is the same work by name.
  [ -n "$repeat" ] || why="$(finished_ok "$slug" "${slug_from_text:+$text}" "$from")"
  [ -z "${why:-}" ] || { echo "agent-queue: $why" >&2; exit "$AQ_EX_FINISHED"; }
  # Under the lock, so two filers at once cannot both pass on the same count.
  hold_title="${title:-$(head -1 <<<"$text")}"
  if [ -n "$AFTER_ROWS" ] || ! pull_ok "$running" "$from" "$from_given"; then add_board_hold; fi
  [ -z "$capped" ] || admit "$from" "$priority" "$tags" "$project" "$slug" "$hold_title" "$adm_held" || add_cap_hold
  check_after "$after" "$slug"
  state=queued sid=''; now="$(now_utc)"
  [ -n "$running" ] && state=running
  [ -z "$running" ] || area_held "$project" "$carea"
  # Only a session taking the item works it. One queueing it for later did not, and outcomes
  # would charge that session's cost and revert count to this item.
  [ -z "$running" ] || sid="$(claude_sid)" || sid=
  # notes writes the story row (link_row, prior_story, file_story, brief_to_row) and can be slow, so
  # the lock is let go while it runs and taken again to write the item: held, a slow notes stalled
  # every queue reader (ar-5606). Back under the lock, the slug, a cause: owner and the cap are checked
  # again, since another add may have come in meanwhile; a row this add filed stays for dispatch to promote.
  unlock
}

# add_takes: `takes` (add --takes, and a plan phase's AQ_ITEM_TAKES) resolved to the open rows it names, as
# `<board>:<id>` (takes_resolve), with the lock let go while notes reads the board. An explicit row another live
# item works is refused, as --row is (live_owner); a plan phase's taken row that a landing closed or another item
# works adds nothing, as file_story leaves it (ar-6672).
add_takes() {
  local t own out="" ph=""
  if [ -n "$takes" ]; then
    out="$(takes_resolve "$takes")" || exit 1
    while IFS= read -r t; do
      [ -n "$t" ] || continue
      own="$(live_owner row "$t" 2>/dev/null)" || own=""
      own="${own%%$'\t'*}"
      [ -z "$own" ] || die "--takes ${t#*:}: $own already works that row; to take it over: agent-queue claim $own"
    done <<<"$out"
  fi
  if [ -n "${AQ_ITEM_TAKES:-}" ]; then
    while IFS= read -r t; do
      [ -n "$t" ] || continue
      [ -z "$(live_owner row "$t" 2>/dev/null)" ] || continue
      ph+="$t"$'\n'
    done < <(takes_resolve "$AQ_ITEM_TAKES" lenient)
  fi
  takes="$(printf '%s\n%s\n' "$out" "$ph" | awk 'NF && !seen[$0]++' | paste -sd' ')"
}

# takes_warn: an add that names an open board row in its title or task, and links it neither as its row nor in
# `takes:`, says so on stderr: its landing would not close that row, and Needs you would keep listing it while
# an agent works it (ar-6921). Only an add by a human or a session, not a machine filer or a plan's phase.
takes_warn() {
  local ids id feed
  [ -z "${AQ_ITEM_PLAN:-}" ] && command -v notes >/dev/null || return 0
  case "$from" in human | session | item:* | ask:*) ;; *) return 0 ;; esac
  ids="$(printf '%s\n%s\n' "${title:-}" "${text:-}" | { grep -oiE '(^|[^A-Za-z0-9-])[a-z]{2,4}-[0-9]+' || true; } | grep -oiE '[a-z]{2,4}-[0-9]+$' | tr 'A-Z' 'a-z' | awk '!seen[$0]++' | awk 'NR<=8')"
  [ -n "$ids" ] || return 0
  feed="$(notes board --json 2>/dev/null)" && [ -n "$feed" ] || return 0
  for id in $ids; do
    [ "$id" != "${srow:-}" ] && [ "$id" != "${row:-}" ] && [ "$id" != "${epic:-}" ] || continue
    [[ " ${takes//[^ ]*:/} " != *" $id "* ]] || continue
    jq -e --arg k "$id" 'any(.rows[]?; .id == $k and .state == "open")' >/dev/null 2>&1 <<<"$feed" || continue
    echo "agent-queue: task names open row $id; pass --takes $id if this work closes it" >&2
  done
}

# add_story: the board row an add works, linked or filed, with the lock let go while notes writes it.
add_story() {
  story='' sboard='' sprof='' srow='' linked_row=''
  # No story row for work with its own record: a canary, a trainee review (the trainee's row), an ask's resume (ask-resume sets its row),
  # a job item (its command is its record: a row would let a failed job un-start it and dispatch promote it as a model session task).
  case "$mode:$from" in
    job:* | *:board:* | *:canary | *:trainee | *:ask:*) ;;
    *) if [ -n "$row" ]; then
         # A row moved to another sheet keeps its id, so its code can name the sheet it left; the
         # sheet the caller named is the other one it can be open on (apo-108 on dodginballs,
         # 2026-11-10). Neither: the code sheet's refusal, as before.
         if linked="$(link_row "$row" "$project" 2>&1)"; then
           story="$linked"
         elif [ "$project" != "$resolved" ] && story="$(link_row "$row" "$resolved" 2>/dev/null)"; then
           project="$resolved"
         else
           printf '%s\n' "$linked" >&2; exit 1
         fi
         linked_row=1
       else
         story="$(prior_story "$slug" "$project")"
         if [ -z "$story" ] && [ -n "$named" ] && story="$(link_row "$named" "$named_project" 2>/dev/null)"; then
           project="$named_project" linked_row=1
           echo "agent-queue: $slug works row $named, which its title names; it closes that row when it lands" >&2
         fi
         [ -n "$story" ] || { story="$(AQ_OVERLAP_OUT=1 AQ_STORY_OWED="$(story_owed "$running" "$from")" file_story "$project" "${title:-$(head -1 <<<"$text")}" "$priority" "$epic" "$want" "$text" "" "" "$tags" "$slug")"; priority_given=''; }
       fi ;;
  esac
  local l kept_lines=''
  while IFS= read -r l; do
    case "$l" in overlaps$'\t'*) overlap="${l#*$'\t'}" ;; *) kept_lines+="${kept_lines:+$'\n'}$l" ;; esac
  done <<<"$story"
  story="$kept_lines"
  story_refused "$story" "$slug" "$project"; [ -z "$story" ] || IFS=$'\t' read -r sboard sprof srow <<<"$story"
  [ -z "$linked_row" ] || brief_to_row "$sboard" "$sprof" "$srow" "$text"
  # A --running add that named no priority records its row's (ar-4374: a default high made 167 of 641
  # high done items, 11-19..21, session records of normal rows).
  if [ -n "$running" ] && [ -n "$linked_row" ] && [ -z "$priority_given" ]; then
    priority="$(board_row_priority "$sboard" "$srow" "$priority")"
  fi
}

# self_door <project> <title> <row> <slug> -- a --running --row record is the board's one other door to the queue besides
# promote (row_door): the promote stage's step on the chain log, with why door=self, so the ledger counts every row that
# reached the queue, not only dispatch's (ar-7277). Written once the item has its row:, as item-added is, and best effort
# like every chain_event: a failed write is a stderr line, never a failed add. A title that names a row is no --row.
self_door() {
  chain_event promote promoted "$1" "$2" --id "$3" --item "$4" --to running --why "door=self"
}

# add_write: back under the lock, the item written, its row marked and, for a running add, the session started.
add_write() {
  lock
  [ -z "$(find_item "$slug")" ] || die "already in the queue: $slug (added while its row was written${story:+; row $srow on $sboard stays open})"
  add_owners "$slug" "$tags" "$pr" "$text" "$from"
  if [ -n "$capped" ] && ! admit "$from" "$priority" "$tags" "$project" "$slug" "$hold_title" "$adm_held"; then
    unlock
    [ -z "$story" ] || echo "agent-queue: row $srow on $sboard is left un-started: dispatch promotes it as the queue drains" >&2
    exit "$AQ_EX_HELD"
  fi
  mkdir -p "$AQ_DIR/$state"
  local f tmp
  f="$AQ_DIR/$state/$(date +%Y%m%d-%H%M%S)-$slug.md"
  tmp="$(mktemp "$AQ_DIR/$state/.add.XXXXXX")" || die "cannot write in $AQ_DIR/$state"
  add_item_text > "$tmp" && mv -- "$tmp" "$f" || die "could not write $f"
  item_event item-added "$f" --to "$state"
  # Under the lock, like item_event: every ingest record is written by the lock's holder (agent_queue_lock.bats, ar-5532).
  [ -z "$running" ] || [ -z "$row" ] || self_door "$project" "${title:-$(head -1 <<<"$text")}" "$srow" "$slug"
  unlock # the rest writes the board (notes) or starts the item, which takes the lock itself
  echo "$state $slug -> $f"
  [ -z "$story" ] || echo "story $srow on the $sboard agent board${epic:+, under $epic}"
  if [ -n "$running" ]; then mark_row "$f" run; elif [ -n "$takes" ] && [ -z "${AQ_ITEM_TAKES-}" ]; then mark_takes "$f" start; fi
  [ -z "$story" ] || [ -z "$priority_given" ] || add_row_prio "$f" "$priority"
  [ -z "$running" ] && [ "${AGENT_QUEUE_START:-1}" = 1 ] || return 0
  # A --plan phase starts from add_plan, once its whole chain is written.
  [ -z "${AQ_ITEM_PLAN:-}" ] || return 0
  [ "$mode" = plan ] || { caller_at_hand "$from" && { [ "$priority" = urgent ] || [ -n "$want" ] || caller_human_session; }; } || return 0
  start_at_add "$f" "$slug" "$priority"
}

# add_overlap -- the add's row is like one a live item holds (file_story's `overlaps <slug>`, ar-7421). The item records
# `overlaps: <slug>`, a fact and never a hold: fleet-dispatch skips a queued one while that item is running, waiting or in review
# (overlap_why), so no close of that item, cancelled or failed, takes this one with it as an after: would (dead_root).
# A --running add is the session's own work, never stopped: the session is told here, and overlap_settle marks or
# tells the other once the item is written.
add_overlap() {
  [ -n "$overlap" ] || return 0
  if [ -n "$running" ]; then
    echo "agent-queue: $slug overlaps $overlap, which already works a row like this one: agent-queue show $overlap; check its work before you build the same thing" >&2
  else
    echo "agent-queue: $slug overlaps $overlap, which already works a row like this one; dispatch skips it while $overlap is running, waiting or in review, unless it is urgent or red; agent-queue set $slug overlaps= clears it" >&2
  fi
}

# overlap_settle -- a --running add that overlaps a live item (add_overlap): a queued one records `overlaps:` this item,
# so dispatch skips it while this one runs, and a running one's session is told. Best effort: a failure is a stderr line, never a failed add.
overlap_settle() {
  local f st sid pane
  [ -n "$overlap" ] && [ -n "$running" ] || return 0
  f="$(find_item "$overlap")" && [ -n "$f" ] || return 0
  st="$(state_of "$f")"
  if [ "$st" = queued ]; then
    # One it already records keeps it: a second slug would let it start when the first is still live.
    [ -z "$(fm_get "$f" overlaps)" ] || return 0
    "$0" set "$overlap" overlaps="$slug" >/dev/null ||
      echo "agent-queue: $overlap did not take overlaps: $slug; mark it with agent-queue set $overlap overlaps=$slug" >&2
    return 0
  fi
  sid="$(fm_get "$f" sessions)"; sid="${sid##* }"
  [ -n "$sid" ] && command -v agent-panel >/dev/null || return 0
  # A session in a dialog would take the text as its answer (agent-ask deliver.sh, in_dialog).
  pane="$(agent-panel list --json 2>/dev/null | jq -rn --arg s "$sid" '[inputs | select(.session_id == $s and .status != "waiting" and (.host // "") == "") | .pane] | first // empty')"
  [ -n "$pane" ] || return 0
  agent-panel send --wait 0 --pane "$pane" "agent-queue: $slug (a session started by hand) works a row like this item's ($overlap): agent-queue show $slug. Check its work before you build the same thing." >/dev/null 2>&1 ||
    echo "agent-queue: could not tell $overlap's session about the overlap" >&2
}

# cmd_add: an add over the admission cap that already has its row (a board pull from promote) leaves
# that row where it is. Only one with no row gets an overflow row: a board pull's
# overflow row was a twin that dispatch skipped to the human sheet beside the first (2026-11-25).
cmd_add() {
  local project="" mode=oneshot priority=high tags="" after="" from=human agent=claude slug=""
  local running="" session="" task=() tag planf="" dry="" check="" weight="" title="" epic="" repeat="" from_given="" want="" row="" takes="" priority_given="" pr="" AQ_ADD_CHECKED="" job_run=""
  # What the steps below share, declared here so each reads and sets cmd_add's own (bash scope is dynamic).
  local text resolved window host named named_project slug_from_text GATES AFTER_ITEMS AFTER_ROWS ADD_HOLD AQ_ADD_STACKS AQ_ADD_REPEAT AQ_ADD_PROJECT capped ctype carea parsed ok
  local why hold_title state now sid story sboard sprof srow linked_row linked adm_held='' overlap=''
  caller_load   # once here: a $(caller_item) below runs in a subshell, which would derive it again
  add_parse_args "$@"
  after="$(word_list "$after")"
  priority="$(add_priority "$priority" "$priority_given$running$want$dry" "$planf" "$tags" "$from")" || exit 1
  # A session's --running add with no priority files its new story at normal, real work in its turn; a
  # row it links gives its own below. The human's add by hand (no session) keeps high (ar-4374).
  [ -z "$running" ] || [ -n "$priority_given" ] || ! caller_in_session || priority=normal
  if [ -n "$planf" ]; then add_plan_cmd; return; fi
  add_check_args
  add_resolve
  # The gates and the add under way (add_admit, add_gates and gates_stack read them).
  GATES='' AFTER_ITEMS='' AFTER_ROWS='' ADD_HOLD='' AQ_ADD_STACKS="$(add_stacks "$text" "$tags")" AQ_ADD_REPEAT="$repeat" AQ_ADD_PROJECT="$project"
  add_admit
  add_hold
  add_takes
  add_story
  add_overlap
  takes_warn
  add_write
  overlap_settle
}

# dispatch_log <text> -- one line in the dispatch log, in fleet-dispatch's own shape, so a start that did
# not happen is told where the ones that did are. Before it, the reason reached only the filer's stderr.
dispatch_log() {
  local d="${FLEET_DISPATCH_DIR:-$HOME/.agent/dispatch}"
  mkdir -p "$d" && printf -- '- %s %s\n' "$(date '+%Y-%m-%d %H:%M')" "$*" >> "$d/log.md"
}

# start_at_add <file> <slug> <priority> -- start a just-queued item now: a plan session, the human's
# urgent ask (it waited up to a dispatch pass, ar-2944), what the human adds from their own interactive
# session or with --want (a normal or low one still waits its turn), and each queued phase of the human's urgent or
# high --plan (a held one waits for a pass: hold_reason). Not a normal or low one (waits_turn), not under the dispatch hold.
# Every outcome but a start is logged here; fleet-dispatch start logs the start itself.
start_at_add() {
  local h w
  w="$(waits_turn "$2" "$3")" && { echo "$w"; dispatch_log "start now: ${w#agent-queue: }"; return 0; }
  # A free desk resource still goes to its best-ranked waiter first (desk_wait).
  h="$(hold_reason "$1")"
  [ -z "$h" ] || { echo "agent-queue: $2 waits its turn ($h), so a dispatch pass starts it"; dispatch_log "start now: $2 waits its turn ($h)"; return 0; }
  w="$(dispatch_held "$2" 2>&1)" && { echo "$w" >&2; dispatch_log "start now: ${w#agent-queue: }"; return 0; }
  # The starter writes this item back through this script: free the lock, and keep the fd out of tmux.
  unlock
  fleet-dispatch start --item "$2" || {
    echo "agent-queue: $2 could not start now, so it stays queued for the next dispatch pass" >&2
    dispatch_log "start now: $2 could not start now, so it stays queued for the next dispatch pass"
  }
}

# start <slug> -- start a queued item now through start_at_add, with its guards (a low one, a desk
# wait and the dispatch hold keep it queued). fleet-dispatch reap calls it for a requeued item of the human's.
cmd_start() {
  local slug="${1:?usage: agent-queue start <slug>}" f
  f="$(find_item "$slug")" && [ "$(state_of "$f")" = queued ] || die "$slug is not queued"
  [ "$(fm_get "$f" from)" = human ] || die "$slug is not the human's: only a pass starts it"
  start_at_add "$f" "$slug" "$(fm_get "$f" priority)"
}

# weight_of <project> <mode> <phases> -> sets WEIGHT, heavy or light, for an item added without
# --weight. Heavy: a plan session (it holds the whole plan), an item that carries two or more
# phases, or a checkout that is a Unity project (a session there runs an editor and pool gates),
# which a listing asks once per project. Else light.
weight_of() {
  local words MEMO_V
  read -ra words <<<"$3"
  [ "$2" != job ] || { WEIGHT=light; return; } # no session: a job item holds no run unit
  if [ "$2" = plan ] || [ "${#words[@]}" -ge 2 ]; then WEIGHT=heavy; return; fi
  memo "unity:$1" unity_weight "$1"
  WEIGHT="$MEMO_V"
}

unity_weight() {
  local dir
  dir="$(project_repo_path "$1" 2>/dev/null)" || dir=""
  if [ -n "$dir" ] && [ -f "$dir/ProjectSettings/ProjectVersion.txt" ]; then echo heavy; else echo light; fi
}

# own_plan_pointer <plan>: a session that queued a plan at another path than its own (one-shot step 1's
# ~/.claude/plans/$AGENT_QUEUE_ITEM.md, the file fleet-sessions reads for it, item_plan) left its own
# open phases behind, so it read WORKING and shepherd never closed it (ar-5445, 2026-11-24). Its file
# becomes a pointer stub, Phase N of <plan> (plan_pointer), N the plan's first open phase, which the
# queued items or the plan's board row hold; the text it had is kept beside it as <file>.queued. Only
# when the queued plan is the session's task (one-shot step 1a): its task names the plan's file, or the
# session wrote the plan after its item started. A session that queues some older plan on the way keeps
# its own phases. Nothing when the session has no plan of its own, it is this plan, it is a stub
# already, or it has no open phase.
own_plan_pointer() {
  local own="$HOME/.claude/plans/${AGENT_QUEUE_ITEM:-}.md" n name f body started
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && [ -f "$own" ] || return 0
  [ "$(realpath -q -- "$own")" != "$1" ] || return 0
  f="$(find_item "$AGENT_QUEUE_ITEM")" && [ -n "$f" ] || return 0
  body="$(fm_body "$f")" started="$(fm_get "$f" started)"
  [[ "$body" == *"$(basename "$1")"* ]] || { [ -n "$started" ] && [ -n "$(find "$1" -newermt "$started" 2>/dev/null)" ]; } || return 0
  [ -z "$(plan_pointer "$own")" ] || return 0
  plan_phase_list "$own" | jq -e 'any(.[]; .state == "open")' >/dev/null 2>&1 || return 0
  IFS=$'\t' read -r n name < <(plan_phase_list "$1" | jq -r 'first(.[] | select(.state == "open" and (.n | type) == "number")) | [.n, .name] | @tsv' 2>/dev/null) || true
  [ -n "${n:-}" ] || return 0
  cp -p -- "$own" "$own.queued" || { echo "agent-queue: $own still lists its own open phases: it could not be kept as $own.queued" >&2; return 0; }
  printf '# %s: queued as %s\n\nPhase %s of %s\n\nagent-queue add --plan queued this work there (ar-5445): its phases are queue items or its board row. The plan this session wrote is kept as %s.queued.\n\n## Phases\n- [ ] queued: %s\n' \
    "$AGENT_QUEUE_ITEM" "$(basename "$1")" "$n" "$1" "$(basename "$own")" "$name" > "$own"
  echo "agent-queue: $own now points at phase $n of $1 (its text is in $own.queued)" >&2
}

# own_plan_item <plan>: the calling session's item ($AGENT_QUEUE_ITEM) is running and a phase of that plan (its plan:).
# cmd_add --plan lets such a session add a line to its own plan (add_plan keeps the filed phases) and file
# the new phase itself: through overflow_row it is a board row all the same, as a dispatched caller's add is.
own_plan_item() {
  local f
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && f="$(find_item "$AGENT_QUEUE_ITEM")" && [[ "$f" == */running/* ]] && [ -n "$(fm_get "$f" plan)" ] &&
    [ "$(realpath -m "$(fm_get "$f" plan)")" = "$(realpath -m "$1")" ]
}

# waiting_item_slugs <board json file> -> a JSON array of the slugs on `item: <slug>` lines in the outbox
# and in each project's `## Inbox`: an automated add's story row goes to the outbox (file_story, exit 4),
# inbox-triage moves it to a project's inbox and files it from there, linking the item (link_item). Any
# read that fails fails the whole list, so no item reads as row-less for want of it.
waiting_item_slugs() {
  local lists pf p
  lists="$(notes outbox list --json)" || return 1
  while IFS=$'\t' read -r pf p; do
    lists+=$'\n'"$(notes --profile "$pf" ptask "$p" inbox --json </dev/null)" || return 1
  done < <(jq -r '.projects[]? | "\(.profile)\t\(.project)"' "$1")
  jq -sc '[.[][] | .details[]? | select(startswith("item: ")) | ltrimstr("item: ")] | unique' <<<"$lists"
}

# backfill_matches <dir>: BRIEF_JQ's records in <dir>/matches, from the queue, the board and the items
# whose row waits in the outbox or an inbox. Files, not arguments: the whole store is past the kernel's
# argument limit. One list: --since widens done to every day and leaves the open states whole.
backfill_matches() {
  "$0" list --json --state all --since 3650d | jq -sc . >"$1/items" &&
    notes board --json >"$1/board" &&
    waiting_item_slugs "$1/board" >"$1/outbox" &&
    jq -j -n --slurpfile i "$1/items" --slurpfile b "$1/board" --slurpfile o "$1/outbox" \
      '$i[0] as $items | $b[0] as $board | $o[0] as $outboxed | '"$BRIEF_JQ" >"$1/matches"
}

cmd_backfill_briefs() {
  local dry="" check="" tmp kind key prof proj text slug stamp brief prio f title lab code srow
  local n=0 filed=0 failed=0 bare=0 none=0 nob=0 unpre=0 inbox=0
  case "${1:-}" in
    --dry-run) dry=1 ;;
    --check) dry=1 check=1 ;;
    '') ;;
    *) die "usage: agent-queue backfill-briefs [--dry-run | --check]" ;;
  esac
  # fd 4 takes the per-row lines: stdout, or nothing for --check. A dup, not a reopen of /dev/stdout,
  # which would truncate a log the caller appends to.
  if [ -n "$check" ]; then exec 4>/dev/null; else exec 4>&1; fi
  command -v notes >/dev/null || die "backfill-briefs: no notes on PATH"
  tmp="$(mktemp -d)" || die "backfill-briefs: no temp dir"
  if ! backfill_matches "$tmp"; then
    rm -rf "$tmp"
    # The doctor's line still, so a busy lock reads as a FAIL that says so, not as no check at all.
    [ -z "$check" ] || { echo "FAIL  briefs: could not read the queue, the board or the outbox (a busy queue lock?), so not checked"; return 1; }
    die "backfill-briefs: could not read the queue, the board or the outbox, or match them"
  fi
  # One record is nine NUL-ended fields (BRIEF_JQ's out), read on fd 3 so no child eats the stream.
  while IFS= read -r -d '' -u 3 kind && IFS= read -r -d '' -u 3 key && IFS= read -r -d '' -u 3 prof &&
    IFS= read -r -d '' -u 3 proj && IFS= read -r -d '' -u 3 text && IFS= read -r -d '' -u 3 slug &&
    IFS= read -r -d '' -u 3 stamp && IFS= read -r -d '' -u 3 brief && IFS= read -r -d '' -u 3 prio; do
    case "$kind" in
    bare) bare=$((bare + 1)) ;;
    none) none=$((none + 1)) ;;
    outbox) inbox=$((inbox + 1)) ;;
    row | prefix)
      if [ -n "$dry" ]; then
        if [ "$kind" = row ]; then echo "$key <- $slug $stamp: $(grep -c '' <<<"$brief") lines"; n=$((n + 1))
        else echo "$key: brief: prefix stripped"; unpre=$((unpre + 1)); fi
        continue
      fi
      # `--brief=` replaces the details whole (a row's own `full:`/`was:` lines are in it), and the
      # = form keeps a brief that opens with a dash a value, not a flag.
      if notes --profile "$prof" ptask "$proj" --agent --exact edit --brief="$brief" -- "$text" </dev/null >/dev/null 2>"$tmp/err"; then
        if [ "$kind" = row ]; then n=$((n + 1)); else unpre=$((unpre + 1)); fi
      else
        failed=$((failed + 1)); echo "agent-queue: $key not written: $(tail -1 "$tmp/err")" >&2
      fi ;;
    new)
      f="$(find_item "$slug")"; [ -n "$f" ] || continue
      IFS=$'\t' read -r _ lab code < <(aq_project_board "$proj")
      if [ -z "$lab" ] || [ -z "$code" ]; then nob=$((nob + 1)); continue; fi
      title="$(fm_get "$f" title)"; [ -n "$title" ] || title="$(head -1 <<<"$brief")"
      if [ -n "$dry" ]; then echo "$slug: no row; would file one on the $proj board with its brief"; filed=$((filed + 1)); continue; fi
      # file_story writes the brief with the row, less a first line that is the title.
      IFS=$'\t' read -r proj prof srow < <(AQ_STORY_OWED=1 file_story "$proj" "$title" "$prio" "" "" "$brief" "" "" "" "$slug" </dev/null)
      [ -n "$srow" ] || { failed=$((failed + 1)); echo "agent-queue: $slug: no story row filed" >&2; continue; }
      if "$0" set "$slug" row="$proj:$srow" lane=agent profile="$prof" </dev/null >/dev/null; then filed=$((filed + 1))
      else failed=$((failed + 1)); echo "agent-queue: $slug: row $proj:$srow filed but not linked; link it with agent-queue set $slug row=$proj:$srow" >&2; fi ;;
    esac
  done 3<"$tmp/matches" >&4
  exec 4>&-
  rm -rf "$tmp"
  if [ -n "$check" ]; then
    # The nightly doctor's line (agentctl-project-index): fleet-bench's doctor_fail counts a FAIL.
    [ $((n + unpre + filed)) -eq 0 ] && { echo "PASS  briefs: every agent row holds the brief its item has$([ "$inbox" = 0 ] || echo "; $inbox open items wait on a row in the outbox, an inbox or not yet linked")"; return 0; }
    echo "FAIL  briefs: $n rows lack the brief their item has, $unpre carry brief: lines, $filed open items have no row (agent-queue backfill-briefs writes them)"
    return 1
  fi
  if [ -n "$dry" ]; then
    printf 'would fill %s rows with a brief, strip brief: from %s, and file %s rows for items with none;' "$n" "$unpre" "$filed"
  else
    printf 'filled %s rows with a brief, stripped brief: from %s, filed %s rows for items with none; %s not written (why is above);' "$n" "$unpre" "$filed" "$failed"
  fi
  echo " $bare linked only to items that repeat the row; $none never worked by an item; $nob row-less items on a project with no board; $inbox whose row waits in the outbox, an inbox or not yet linked"
  [ "$failed" -eq 0 ]
}
