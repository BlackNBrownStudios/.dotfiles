# shellcheck shell=bash
# fleet-dispatch lib/fill.sh: Tops the queue up from the board and promotes rows into it, epic rows included (fill, promote, pull-after).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# candidates_drop <project> <lane> <key> -- take a promoted row out of the snapshot now, so the fold
# does not offer it again until the next pass rewrites the file. The mtime is the pass's, since the
# fold's `as of` is when the list was computed.
candidates_drop() {
  [ -s "$CANDIDATES" ] || return 0
  jq -c --arg p "$1" --arg l "$2" --arg k "$3" 'select(.project != $p or .owner != $l or .key != $k)' \
    "$CANDIDATES" > "$CANDIDATES.$$" 2>/dev/null && touch -r "$CANDIDATES" "$CANDIDATES.$$" \
    && mv -f "$CANDIDATES.$$" "$CANDIDATES" || rm -f "$CANDIDATES.$$"
}

# picks <candidates> <room> -> the rows to launch: the row's latest verdict is a dispatch made
# under a policy that still defines its rule, for its current text, S or M, clear, agent-only, naming one area, and
# judged no higher a tier than the row counts as (all checked here too, so a lax verdict cannot
# launch anything); never two on an area, held by an active item or picked now; in RANK_JQ order.
# A triage_queued red is triage_promote's, so neither picks nor t3_ready takes one.
# A `gated` row (cmd_candidates: its gates all cleared) is committed work: no verdict or size
# is asked of it, only the tier ceiling, and a `failed` verdict (its session died) still holds it. It
# keeps the area a verdict named, so the area rule still holds it; with none it is its own (area_key).
picks() {
  local cands="$1" room="$2" ranked
  [ "$room" -gt 0 ] && [ -n "$cands" ] || return 0
  ranked=$(picks_ranked "$cands") || return
  # The cut loads RANK_JQ alone (area_key, rank): a ROW_JQ def it needs goes in picks_ranked.
  # bounded: room is one integer
  jq -c --argjson room "$room" "$RANK_JQ"'unique_by([.project, area_key]) | rank | .[:$room] | .[]' <<<"$ranked"
}

# picks_ranked <candidates> -> one JSON array: every row picks may take, its area set, in RANK_JQ order, before
# its one-row-an-area cut, so the first of an area is the one picks takes; day_ranked adds the tier-3 rows to it.
picks_ranked() {
  # bounded: each project's game names, the policy's rule names and one integer
  jq -sc --slurpfile triage_queued <(triage_queued_json "$1") --argjson games "$(game_areas <<<"$1")" --argjson prules "$(policy_rules)" --argjson max "$UNATTENDED_TIER_CEILING" \
    --slurpfile v <(latest_verdicts) "$RANK_JQ$ROW_JQ"'
    ($v | map({key: ([.project, .owner, .key] | tostring), value: .}) | from_entries) as $by
    | map(select(triage_queued | not) | . as $c | $by[[.project, .owner, .key] | tostring] as $d
      | if $c.gated == true then
          select(($d == null or $d.verdict != "failed") and ($c.tier | type) == "number" and $c.tier <= $max) | . + {area: row_area($d; $games)}
        else
          ($c | triage_red) as $red
          | select($d != null and ($d.verdict == "dispatch" or ($d | red_unclear($c)))
              and (eff_size($d) | IN("S", "M"))
              and ($d.clear == true or $red) and $d.agent_only == true and ($d | usable($prules)) and ($d | holds($c))
              and ($d.tier | type) == "number" and $d.tier <= $c.tier and $c.tier <= $max
              and ($d.area | type) == "string" and ($d.area != "" or $red))
          | . + {area: row_area($d; $games)} end)
    | rank' <<<"$1"
}

# fill_held_record -- after a real pass, under its lock: FILL_HELD_REC counts the passes in a row whose fill held on
# a board behind origin (stores_fresh board said no), with the first one's time and this pass's; a pass whose board was fresh
# writes 0, and one that read no board (a promote hold, the queue at the low water) leaves the record as it is. A run
# whose last pass is over DISPATCH_STARVED_MIN old starts again at the next held one: the passes stopped or read no
# board between, or the lease was on another host. starved reads it (fill_held_streak).
# 2026-12-08: 33 passes in a row held their fill from 04:54 while starts went on, so nothing paged and the queue drained to 5.
fill_held_record() {
  local now n=0 was first last
  [ -n "${FRESH_BOARD:-}" ] || return 0
  now=$(date +%s) first=$now
  if [ "${FRESH_BOARD:-}" = no ]; then
    read -r was first last 2>/dev/null <"$FILL_HELD_REC" || :
    if [[ "${was:-}" =~ ^[1-9][0-9]*$ && "${first:-}" =~ ^[0-9]+$ && "${last:-}" =~ ^[0-9]+$ ]] &&
      [ "$last" -ge $(( now - DISPATCH_STARVED_MIN * 60 )) ]; then n=$was; else first=$now; fi
    n=$(( n + 1 ))
  fi
  mkdir -p "${FILL_HELD_REC%/*}" && printf '%s %s %s\n' "$n" "$first" "$now" >"$FILL_HELD_REC.$$" && mv -f "$FILL_HELD_REC.$$" "$FILL_HELD_REC" ||
    { rm -f "$FILL_HELD_REC.$$"; say "fill: could not write $FILL_HELD_REC"; }
  return 0
}

# unjudged_rows ->the open rows no verdict covers yet, tier-3 rows and day candidates, once each. A
# row both list goes to the judge as its tier-3 copy (tier 3, the highest the gate allows it), so the
# judge may `dispatch` it at any tier: picks takes a tier 1 or 2 dispatch, t3_ready a tier 3 one.
# A gated row (cmd_candidates) is never judged: its gates cleared, so it is committed work.
unjudged_rows() { { t3_rows "$(judged_keys)" judging; cmd_candidates; } | jq -sc 'map(select(.gated | not)) | unique_by([.project, .owner, .key])[]'; }

# fill_now <room> -- `fill` by hand: up to <room> day picks (fill_day).
fill_now() { fill_day "$1"; }

# judge_once -- judge the open rows no verdict covers, once a pass, however many fills ask. A dry
# run never judges: it names what the cache says, and verdicts.jsonl stays as it was. A budget stop
# is not a failed fill: the cached verdicts still pick, and settle names the stop.
# One judge at a time across the pass and a promote on a board save (fill_wake), under $DIR/.judge: the rows are read
# after the wait, so a row the other just judged is not asked about twice.
judge_once() {
  local fd
  if [ -z "${JUDGE_RC:-}" ]; then
    JUDGE_RC=0
    if [ "$DRY" != 1 ]; then
      mkdir -p "$DIR"; exec {fd}>"$DIR/.judge"; flock "$fd"
      judge "$(OFF_SAY=1 unjudged_rows)"; JUDGE_RC=$?
      exec {fd}>&-
    fi
  fi
  [ "$JUDGE_RC" = "$EX_BUDGET" ] || return "$JUDGE_RC"
}

# day_ranked <candidates> -> one JSON array: every row picks may take (picks_ranked) and the tier-3 rows (t3_picks,
# which merge behind the red-fix gate), in RANK_JQ order, before day_picks' one-row-an-area cut, so the first of an
# area is the one day_picks starts. row_state_facts reads it to name the row ahead of each other one (ar-10337).
# Status 1 when a read failed, with the rows the other reads gave still printed.
day_ranked() {
  local day t3 rc=0
  day=$(picks_ranked "$1") || { day='[]'; rc=1; }
  t3=$(t3_rows '') && t3=$(t3_picks "$t3") || rc=1
  { printf '%s\n' "$day"; jq -sc . <<<"$t3"; } | jq -sc "$RANK_JQ"'add | rank' && return "$rc"
}

# day_picks <room> -> the rows a session may take: day_ranked over every open row, judged ones included (a row
# judged on an earlier pass can be picked now), one row an area, up to <room>. Both its reads take the held areas
# from one queue read (ACTIVE_SNAP, active_items): picking moves no item. A failed read drops only its own rows.
day_picks() {
  local ACTIVE_SNAP; ACTIVE_SNAP=$(active_items) || unset ACTIVE_SNAP
  day_ranked "$(all_open)" | jq -c --slurpfile room <(printf '%s\n' "$1") "$RANK_JQ"'unique_by([.project, area_key]) | rank | .[:$room[0]] | .[]'
}

# row_task <candidate row> -> the task promote gives its item: the row's own words, its checkbox and its leading
# #tags cut (BOARD_TAGS_ERE, as row_words cuts them), so a row filed as written (`#from/fleet-bench check(alert): ...`)
# gives an item whose title starts with its key, which start.sh's cause_line, spent-asks' red_family and triage_kind read.
row_task() {
  local t
  t=$(jq -r .text <<<"$1" | sed 's/^- \[.\] //')
  [[ "$t" =~ $BOARD_TAGS_ERE && -n "${t:${#BASH_REMATCH[0]}}" ]] && t=${t:${#BASH_REMATCH[0]}}   # a row of only tags keeps them: promote needs a task
  printf '%s\n' "$t"
}

# top_up_fill -- after every pass, top the queue up to the low water from the board, whatever
# held the pass's starts: the dispatch hold, a closed gate or a full pace target stops starts only. Only
# the promote hold and a board behind origin (fill_day) stop it (the human, 2026-12-01: nothing stops
# board -> queue; 2026-12-06 removed the queue cap that was the one other stop). The run verb calls it after the pass, under its lock, just before the judge (main).
# rc 2 when the queue cannot be read, so fill_wake does not call it the judge's failure.
top_up_fill() {
  local want
  # The pass's own fill already took every row the board offered, and the judge ran once a pass: a second
  # walk this pass would find the same rows (a sibling picks left out for a promoted row's area waits for the next pass), about 20s for none (ar-7459).
  if [ -n "${FILL_DRAINED:-}" ]; then say "top-up: this pass's fill took every row the board offers, so the board is not walked again"; return 0; fi
  local depth; pass_queue && depth=$(queue_depth) || { say "top-up: the queue's runnable items could not be read, so no row is promoted"; return 2; }
  want=$(( DISPATCH_LOW_WATER - depth ))
  [ "$want" -gt 0 ] || return 0
  say "top-up: the queue is under the low water $DISPATCH_LOW_WATER, so $want row(s) may be promoted whatever holds starts"
  fill_day "$want"
}

# backfill_fill <room> <floors> <gate> -- after the pass's own fill: when it found no row that qualifies (FILLED 0)
# with no floor, no gate and no promote hold, open the backfill projects (#dispatch/backfill, BACKFILL_OPEN: off_project
# lets them through, for this one fill only) and fill once more, so their rows go only once no other board has one.
# Rows a gate holds (load, pace: <gate>) never open it, and a real pass at a gate never gets here. A fill asked for no
# row (<room> 0) took none whatever the boards hold, so it opens nothing either. While the fill took rows, or the judge
# stopped on its budget with rows of other boards unread, it says the backfill projects wait. The judge runs again,
# so their unjudged rows are judged.
backfill_fill() {
  [ -n "${DISPATCH_BACKFILL_PROJECTS:-}" ] && [ -z "${BACKFILL_OPEN:-}" ] && [ -z "$2$3$FILL_HELD" ] && [ "$1" -gt 0 ] || return 0
  if [ "$FILLED" -gt 0 ]; then say "backfill: $DISPATCH_BACKFILL_PROJECTS wait, since other boards have rows that qualify"; return 0; fi
  if [ "${JUDGE_RC:-}" = "$EX_BUDGET" ]; then say "backfill: $DISPATCH_BACKFILL_PROJECTS wait, since the judge stopped on its budget before every other board's rows were judged"; return 0; fi
  say "backfill: no other board has a row that qualifies, so the backfill projects ($DISPATCH_BACKFILL_PROJECTS) are read"
  local BACKFILL_OPEN=1
  unset JUDGE_RC
  fill_day "$1" "" committed
}

# fill_promote_held -> rc 0 and why on stdout while the promote stage's hold (stage_held promote) stops a fill:
# fill_day reads it before the judge's model calls, and promote() reads it again for each row (promote_held).
fill_promote_held() {
  local held
  held=$(stage_held promote) || return 1
  echo "promote is held, so no row is promoted (${held#held: })"
}

# fill_day <room> [floors] [committed] -- promote up to <room> day_picks into the queue, `from: board:`;
# with `committed` (a run pass's fill) every committed (`gated`) pick goes too, ahead of the
# <room> others, since its gates clearing is its start. A cleanup
# row's item is tagged `cleanup` (the floor counts them), and every item `tier<N>` (item_tier). With
# `cleanup`, `requested`, `gated`, `sprint`, `ask` or `project:<name>` (the floors: over the low water, and sprint_top_up's and ask_top_up's on every
# pass) every scan under it, the judge's included when this pass has not judged yet, reads only those rows
# (floor_row). FILL_DRAINED is
# set when a real fill with no floor took every pick day_picks offered, which top_up_fill reads.
fill_day() {
  local picked c tags pl CLEANUP_ONLY=${CLEANUP_ONLY:-} REQUESTED_ONLY=${REQUESTED_ONLY:-}
  [[ " ${2:-} " != *" cleanup "* ]] || CLEANUP_ONLY=1
  [[ " ${2:-} " != *" requested "* ]] || REQUESTED_ONLY=1
  local GATED_ONLY=${GATED_ONLY:-} SPRINT_ONLY=${SPRINT_ONLY:-} FLOOR_PROJECTS=${FLOOR_PROJECTS:-} f
  [[ " ${2:-} " != *" gated "* ]] || GATED_ONLY=1
  for f in ${2:-}; do [[ "$f" != project:* ]] || FLOOR_PROJECTS="${FLOOR_PROJECTS:+$FLOOR_PROJECTS }${f#project:}"; done
  [[ " ${2:-} " != *" sprint "* ]] || SPRINT_ONLY=1
  local ASK_ONLY=${ASK_ONLY:-}
  [[ " ${2:-} " != *" ask "* ]] || ASK_ONLY=1
  local filled_projects=''
  FILLED=0 FLOOR_SHORT='' FILL_DRAINED=''
  # The promote hold stops a fill; then a real fill wants its board up to origin, but not the `ask` floor (promote reads its gates).
  FILL_HELD=$(fill_promote_held) || [ "$DRY" = 1 ] || [[ " ${2:-} " == *" ask "* ]] || stores_fresh board 'fill held: this store could not be brought up to origin, so its board may be behind' || FILL_HELD="this store could not be brought up to origin, so no row is promoted from a board that may be behind"
  [ -z "$FILL_HELD" ] || { say "fill: $FILL_HELD"; return 0; }
  # Committed rows alone want no judge: a gated row is never judged (unjudged_rows).
  load_pool_idle   # once, before the judge's and the picks' subshells
  [ "${2:-}" = gated ] || judge_once || return 1
  local offered
  picked=$(day_picks 999); offered=$(grep -c . <<<"$picked" || true)
  if [ -n "${3:-}" ]; then
    picked=$(jq -c 'select(.gated == true)' <<<"$picked"; jq -c 'select(.gated != true)' <<<"$picked" | awk -v n="$1" 'NR<=n')
  else
    picked=$(head -n "$1" <<<"$picked")
  fi
  [ -n "${2:-}" ] || [ "$DRY" = 1 ] || [ "$(grep -c . <<<"$picked" || true)" -lt "$offered" ] || FILL_DRAINED=1
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    FILLED=$(( FILLED + 1 )); filled_projects+="$(jq -r '.project // ""' <<<"$c") "
    if [ "$DRY" = 1 ]; then echo "would queue: $(jq -r '"\(.project) (\(.stage)) \(.owner), \(.worker), \(.area), \(.priority): \(.key) [\(.why // "")]"' <<<"$c")"
    else
      tags=$(jq -r '[if .cleanup == 0 then "cleanup" else empty end, if .tier then "tier\(.tier)" else empty end] | join(" ")' <<<"$c")
      # The idle-pool rank term, logged per pick so its effect can be counted against pool_busy_share.
      pl=$(jq -r 'select((.pool_idle // "") != "") | "rank term idle pool \(.pool_idle): \(.project) \(.owner) row \(.key)"' <<<"$c")
      [ -z "$pl" ] || logline "$pl"
      promote "$c" "$tags" "$(row_task "$c")"
    fi
  done <<<"$picked"
  [ "$FILLED" = 0 ] || [ "$DRY" = 1 ] || unset NEXT_QUEUED   # promoted rows changed the queue (pass_queue)
  { [ -z "${2:-}" ] || [ -n "${FLOOR_PROJECTS:-}" ]; } && floor_shortfall "$filled_projects"   # the main fill or a project floor: say what a project floor lacks
  return 0
}

# item_tag_depth <tag> -> the runnable items carrying <tag>: what a class top-up (cleanup, requested) measures.
# rc 1, said on stderr, when the queue cannot be read.
item_tag_depth() {
  local q; q=$(queued_items) || { echo "item_tag_depth: the queue's runnable items could not be read" >&2; return 1; }
  jq -c --arg t " $1 " 'select((" " + (.tags // "") + " ") | contains($t))' <<<"$q" | grep -c . || true
}

# project_gaps -> one `<gap> <project>...` line per classes.json class that names `projects` and sets a
# min_live (unity, trader), while its projects' live items (the active list less review) and runnable ones
# (queued, no hold) together are fewer than that min_live: the project floor's top-up above the low
# water, so a project the human did not put on focus still has sessions while a focus project fills the
# queue (plan fleet-product-work-first P4: at 14:03 on 2026-11-23, 34 Unity items queued and no trader
# one). It counts a project's items whatever class they rank in, as the floor is that project's
# sessions: a #requested trader item ranks in `requested` and is still a trader session. Nothing when
# the mix is off or either read fails.
project_gaps() {
  local mix active
  mix=$(agent-queue mix --json 2>/dev/null) && active=$(active_items) || return 0
  jq -rs --slurpfile m <(printf '%s\n' "$mix") 'if $m[0].on != true then empty else . as $it
    | $m[0].classes[] | select(.min_live > 0 and ((.projects // []) | length) > 0) | .projects as $ps
    | ([$it[] | select((.project // "") as $p | any($ps[]; . == $p)) | select((.mode // "") != "job")
        | select(.state != "review" and (.state != "queued" or .hold == null))] | length) as $n
    | select(.min_live > $n) | "\(.min_live - $n) \($ps | join(" "))" end' <<<"$active" 2>/dev/null || true
}

# floor_shortfall <filled projects> -- at the end of fill_day, given the projects of the rows it promoted: for each class of project_gaps (`<gap> <project>...`, a class's gap counted
# over all its projects) still under its min_live after this fill, say and log one line per project naming the shortfall
# and why that project's open rows could not fill it (ar-6532: trader sat at 0 of min_live 2 for days, and no pass
# said why). The reasons are counted from the last pass's candidates snapshot ($CANDIDATES, `suggest`'s `blocked`;
# a read of it costs nothing, a live suggest costs seconds a pass), each open row once under its first reason.
# FLOOR_SHORT carries the lines to the pass's settle line, and each line is a dispatch `floor-short` chain event from
# its project when its count changed (floor_short_event), so the record shows the shortfall now log.md is gone (#4915
# review). Reporting only: no gate, hold or judge rule reads it.
floor_shortfall() {
  local pgaps; pgaps=$(project_gaps)
  local gap ps p have short why line shorts=''
  while read -r gap ps; do
    [ -n "$gap" ] || continue
    have=$(for p in $ps; do tr ' ' '\n' <<<"${1:-}" | grep -cxF -- "$p" || true; done | awk '{ n += $1 } END { print n + 0 }')
    short=$gap; [ "$DRY" != 1 ] || short=$(( gap - have ))   # a real pass queued what it promoted, so project_gaps is already net of it
    [ "$short" -gt 0 ] || continue
    for p in $ps; do
      if [ -s "$CANDIDATES" ]; then
        why=$(jq -rs --arg p "$p" 'map(select(.project == $p)) as $r
          | def cat: if . == null then "eligible but ranked out (area, rank or share)"
              elif startswith("waits on") then "waits on a gate or an ask"
              elif startswith("a parent") then "a parent with open children"
              elif startswith("judge") then "judge skip" elif startswith("tier") then "tier gate"
              else (sub(":.*$"; "") | .[0:40]) end;
            "\($r | length) open rows (last pass): " + ($r | map(.blocked[0] | cat) | group_by(.) | map("\(length) \(.[0])")
              | join(", ") | if . == "" then "none" else . end)' "$CANDIDATES" 2>/dev/null) || why="the last pass's candidates could not be read"
      else why="no candidates snapshot yet"; fi
      line="$p still $short under its min_live, this fill promoted $have for its class: $why"
      FLOOR_SHORT+="${FLOOR_SHORT:+; }$line"
      say "$line"
      shorts+=" $p"; floor_short_event "$p" "$short" "$line"
    done
  done <<<"$pgaps"
  floor_shorts_keep "$shorts"
}

# floor_short_event <project> <short> <line> -- one dispatch `floor-short` event with <line> when <project>'s FLOOR_SHORTS
# stamp names another short count, or none, or is a day old, so a shortfall that lasts writes once a day while it does
# (a day-window reader still sees it), never once a pass (the timer's 15 min, and the backfill and top-up fills call
# floor_shortfall again in the same pass), as skipped events go by change of gate. A dry run writes nothing.
floor_short_event() {
  [ "${DRY:-0}" != 1 ] || return 0   # mechanism: DRY is a dry run's own mark, never a setting
  local now tmp=$FLOOR_SHORTS.$BASHPID; now=$(date +%s)   # tmp set here: a simple command's redirect expands $BASHPID in its child
  # mechanism: 86400, the day a day-window reader of the record (record_day, notes log --days 1) looks back
  awk -F'\t' -v p="$1" -v n="$2" -v cut="$(( now - 86400 ))" '$1 == p && $2 == n && $3 >= cut { f = 1 } END { exit !f }' "$FLOOR_SHORTS" 2>/dev/null && return 0
  dispatch_event floor-short "$1" "$3"
  mkdir -p "${FLOOR_SHORTS%/*}" || return 0
  { awk -F'\t' -v p="$1" '$1 != p' "$FLOOR_SHORTS" 2>/dev/null; printf '%s\t%s\t%s\n' "$1" "$2" "$now"; } > "$tmp" && mv -f "$tmp" "$FLOOR_SHORTS"
}
# floor_shorts_keep <projects> -- drop the FLOOR_SHORTS stamps of every project not in <projects> (the ones still short
# this fill), so a floor that filled and falls short again writes a new event. A dry run keeps them.
floor_shorts_keep() {
  [ "${DRY:-0}" != 1 ] && [ -s "$FLOOR_SHORTS" ] || return 0   # mechanism: DRY is a dry run's own mark, never a setting
  local tmp=$FLOOR_SHORTS.$BASHPID
  awk -F'\t' -v keep=" $1 " 'index(keep, " " $1 " ")' "$FLOOR_SHORTS" > "$tmp" && mv -f "$tmp" "$FLOOR_SHORTS"
}

# class_gap <class> <tag> -> how many runnable items carrying <tag> the class lacks under its classes.json
# min_live (the number the mix and this top-up share), 0 when the mix is off, the class has none, or
# `agent-queue mix` cannot be read. The tag, not the class, counts the items: a cleanup row of kind fix
# is in the bug class (agent-queue CLASS_JQ), and the requested class also holds every item from the human.
class_gap() {
  local min; min=$(agent-queue mix --json 2>/dev/null | jq -r --arg c "$1" 'if .on == true then [.classes[] | select(.name == $c) | .min_live][0] // 0 else 0 end' 2>/dev/null) || min=0
  [[ "$min" =~ ^[0-9]+$ ]] || min=0
  [ "$min" -gt 0 ] || { echo 0; return; }
  local depth; depth=$(item_tag_depth "$2") || return 1
  local gap=$(( min - depth )); [ "$gap" -gt 0 ] || gap=0
  echo "$gap"
}

# take_epic <profile> <project> <epic id> [repeat] -- take an epic row on by lifecycle.md "Taking an
# epic on" (promote's call for an `epic(` row), never as one item: the epic row stays open, and no
# session holds the whole epic. promote has already read the epic row's own gates (#after/, #ask/,
# #hold/). The first path that fits wins:
#  1. the human first: an open decide( leaf (#of/<epic>) holds it, and nothing is taken.
#  2. a plan chain: a plan whose epic: line names it and has an open phase (not superseded). One whose
#     chain is in the queue is in flight; one the human approved whose session is gone (plans_orphaned,
#     as reconcile_plans reads it) is queued as its chain (agent-queue add --plan --from auto:epics);
#     any other (not approved, or its own session still holds it) holds the epic for the human.
#  3. the board: its agent-lane leaves stay there, and dispatch takes them leaf by leaf. The human's
#     own Start ([repeat], cmd_promote) tags each open s or m one whose kind dispatches
#     (kind_off) #requested, so the requested floor takes them first; an l or xl leaf is named
#     as needing a plan (row-state shapes it as it does any l row).
# rc 1, the why said, when nothing is taken; else rc 0 with nothing for the caller to start, and what
# was taken in EPIC_TOOK (cmd_start --brief says it).
take_epic() {
  local prof="$1" project="$2" id="$3" repeat="${4-}" board leaves dec plans f orphans active items queue=() flight=() wait=() out rc
  local k kind size sheet stage why taggable=() big=()
  board=$(notes board --json 2>/dev/null) || { say "skip $project: epic $id: notes board --json failed, so its leaves cannot be read"; return 1; }
  leaves=$(jq -c --arg p "$project" --arg e "$id" '.rows[]? | select(.project == $p and .parent == $e and .id != null and .state != "done")' <<<"$board")
  dec=$(jq -r 'select(.type == "decide") | .id' <<<"$leaves" | paste -sd' ' -)
  [ -z "$dec" ] || { say "skip $project: epic $id waits on the human: open decide row $dec"; return 1; }
  plans=$(epic_plans | jq -r --arg e "$id" 'select(.epic == $e and any(.phases[]; .state == "open")) | .file')
  if [ -n "$plans" ]; then
    # In flight: an active item names the plan, or a phase it filed waits on its board row (plan_gated_rows).
    orphans=$(plans_orphaned) && active=$(active_items) ||
      { say "skip $project: epic $id: the plan ledger, sessions or queue cannot be read, so its plans' chains cannot be"; return 1; }
    items=$({ printf '%s\n' "$active"; plan_gated_rows "$board" 2>/dev/null; } | jq -sc .)
    while IFS= read -r f; do
      if jq -e --arg p "$f" "$PLAN_ITEMS_JQ"' any(.[]; names_plan($p))' <<<"$items" >/dev/null; then flight+=("${f##*/}")
      elif grep -q . <<<"$(jq -e --arg n "${f##*/}" 'select((.plan // "") | split("/") | last == $n)' <<<"$orphans" 2>/dev/null)"; then queue+=("$f")
      else wait+=("${f##*/}"); fi
    done <<<"$plans"
  fi
  [ "${#wait[@]}" = 0 ] ||
    { say "skip $project: epic $id waits on the human: its plan ${wait[*]} has no approval in the last $PLAN_LEDGER_DAYS days (plan-approved.sh), or the session that approved it is still live"; return 1; }
  for f in "${queue[@]}"; do
    rc=0
    out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$f" --project "$project" --priority low --from auto:epics 2>&1) || rc=$?
    # Held: its phases filed on their gated board rows, which dispatch pulls as each gate clears (reconcile_plans).
    if [ "$rc" -eq 0 ] || [ "$rc" -eq "$AQ_EX_HELD" ]; then flight+=("${f##*/}"); logline "took epic $id on $project as the chain of $(basename "$f")"
    else say "epic $id: could not queue the chain of $f: $out"; fi
  done
  if [ "${#queue[@]}" -gt 0 ] || [ "${#flight[@]}" -gt 0 ]; then
    [ "${#flight[@]}" -gt 0 ] || { say "skip $project: epic $id: no chain of its plans could be queued"; return 1; }
    EPIC_TOOK="took $project epic $id: the chain of ${flight[*]}"
    echo "$EPIC_TOOK"
    return 0
  fi
  [ -n "$(jq -r 'select(.owner == "agent" and .type != "epic") | .id' <<<"$leaves")" ] ||
    { say "skip $project: epic $id has nothing to take: no story on the agent board and no plan (lifecycle.md, Writing an epic's stories)"; return 1; }
  sheet=$(np "$prof" projects 2>/dev/null | awk -F'\t' -v p="$project" '$1 == p { print $2; exit }')
  stage=$(stage_of "$sheet") && [ -n "$stage" ] ||
    { say "skip $project: epic $id: its project's stage cannot be read, so whether its stories dispatch cannot be"; return 1; }
  dispatchable "$stage" || { say "skip $project: epic $id: its project is at stage $stage, before dev, so dispatch starts none of its stories but the stage rollup row and the rows under it, which the board walks take (draft_scope)"; return 1; }
  why=$(off_project "$project")
  [ -z "$why" ] || { say "skip $project: epic $id: $why"; return 1; }
  load_kinds
  while IFS=$'\t' read -r k kind size; do
    [ -n "$k" ] || continue
    case "$size" in l | xl) big+=("$k"); continue ;; esac
    [ -z "$(kind_off "$kind")" ] || continue
    taggable+=("$k")
  done < <(jq -r 'select(.owner == "agent" and .state == "open" and .type != "epic" and .requested != true)
    | [.id, (.type // "-"), ((.size // "-") | ascii_downcase)] | @tsv' <<<"$leaves")
  if [ -n "$repeat" ]; then
    for k in "${taggable[@]}"; do
      np "$prof" ptask "$project" --owner agent tag --add requested "$k" >/dev/null 2>&1 || say "epic $id: could not tag $k #requested"
    done
    [ "${#taggable[@]}" = 0 ] || logline "took epic $id on $project on the board: ${taggable[*]} tagged #requested"
  fi
  EPIC_TOOK="took $project epic $id: its stories dispatch leaf by leaf from the board${repeat:+, ${#taggable[@]} tagged #requested}${big[*]:+; ${big[*]} need a plan (size l or xl)}"
  echo "$EPIC_TOOK"
  return 0
}

# parent_gate <project> <key> -- refuse (return 1, the why said) a row the board feed's open_of names as a
# parent: one closes when its children do, so its own session runs empty (ar-1836, started three times under
# its open child ar-5600). `start --now` (START_NOW) takes one and logs it. A feed it cannot read, or one
# with no open_of (an old notes), is said and passes: load_extras already holds a pass on it, and a failed
# read must not stop every hand start and triage restart over a check that matters to few rows.
parent_gate() {
  local feed kids=''
  feed=$(promote_feed) && kids=$(jq -r --arg k "$2" '.open_of // empty | .[$k] // 0' <<<"$feed" 2>/dev/null)
  [[ "$kids" =~ ^[0-9]+$ ]] || { say "promote $2: no open_of from notes board --json, so it may be a parent (an old notes? notes-bootstrap --build-only)"; return 0; }
  [ "$kids" != 0 ] || return 0
  [ -n "${START_NOW:-}" ] || { say "skip $1: $2 is a parent: $kids open row(s) name it in #of/, so it closes when they do (start a child, or start --now)"; return 1; }
  logline "human start past a parent: $1 $2 ($kids open child row(s))"
}

# promote_held <project> <row id> [title] -> rc 0 when the promote stage's hold (stage_held promote) stops this
# promote, with why on stderr. It sits at promote()'s top, so it stops every automatic path: a pass's fill,
# pull-after, triage's promote, the trainee floor and a hand `fleet-dispatch fill`. The human's own Start passes
# it and the log says so: cmd_start or cmd_promote (PROMOTE_HAND) run by the human (caller_start, as the Board
# tab's Start runs from agent-web). Each refusal writes the ledger's promote `held` for the row.
promote_held() {
  local why
  why=$(stage_held promote) || return 1
  if [ -n "${PROMOTE_HAND:-}" ] && caller_start; then
    logline "human start past the promote hold: $1 row $2 (${why#held: })"; return 1
  fi
  say "skip $1: promote is held, so $2 stays on the board (${why#held: })"
  promote_event held "$1" "${3:-$2}" --id "$2" --why "${why#held: }"
  return 0
}

# row_start_gate <project> <key> <row line> -- the last refusals before a row's start (return 1, the why said). An off
# project's row stays with the human on every path to the queue (off_project): a hand promote, the Board
# tab's Start and a triage --restart too, since a queue-or-off pass promoted ~300 game rows past
# #dispatch/off (2026-12-01, ar-7273). Only `start --now` (START_NOW) takes one, logged once the row also
# passed parent_gate. An epic never gets here: take_epic reads off_project itself.
row_start_gate() {
  local off core
  off=$(off_project "$1")
  [ -z "$off" ] || [ -n "${START_NOW:-}" ] || { say "skip $1: $2: $off (only fleet-dispatch start --now takes it)"; return 1; }
  parent_gate "$1" "$2" || return 1
  [ -z "$off" ] || logline "human start past #dispatch/off: $1 $2"
  # A core project (#dispatch/core) starts its core rows alone, on this path too: its parked rows were refused by the
  # fill's walk, and a hand promote or the Board tab's Start must not take one past it.
  core=$(core_gate "$1" "$2" "$3") || { say "skip $1: $2: notes board --json failed, so the core-only check has no board"; return 1; }
  [ -z "$core" ] || [ -n "${START_NOW:-}" ] || { say "skip $1: $2: $core (only fleet-dispatch start --now takes it)"; return 1; }
  [ -z "$core" ] || logline "human start past #dispatch/core: $1 $2"
}

# promote_refused -- what promote does with a row agent-queue add refused (rc, out), reading promote's locals: the
# row stays started, goes back un-started, or goes back with a failed verdict, each said on the log.
# promote_refused: promote's answer to a refused add; reads promote's locals (rc, out, project, id, title,
# key, lane, plan, gone) by dynamic scope.
promote_refused() {
  promote_event refused "$project" "${title:-$key}" --id "$id" --why "${out#agent-queue: }"
  # The row's own item already finished ok, so its work landed and the row escaped closing. An agent
  # row stays started: the orphan pass closes it on that item's merge proof (land_orphan), on the ok
  # item itself when it has no PR (agent-queue reclose), or hands it back after DISPATCH_ORPHAN_ROW_HOURS (a PR still
  # open holds it first, for DISPATCH_ORPHAN_HOURS plus a day).
  # A human row goes back now with a failed verdict naming why, marked `hold` since a retry cannot
  # change it (in_force), so neither is queued again every pass. The human's own Start (cmd_promote)
  # passes --repeat instead.
  # A plan row whose phases all landed, or whose plan is gone, has no item for the orphan pass to
  # close it on, so it goes back with a failed verdict whatever its lane.
  if [ "$rc" -eq "$AQ_EX_FINISHED" ] || [ -n "$gone" ]; then
    if [ "$lane" = agent ] && [ -z "$plan" ]; then say "skip $project: row left started for the orphan pass: ${out#agent-queue: }"; return; fi
    np "$prof" ptask "$project" "${flag[@]}" unstart "$id" >/dev/null 2>&1
    mkdir -p "$DIR"
    jq -cn --arg p "$project" --arg l "$lane" --arg k "$key" --arg r "${out#agent-queue: }" --arg at "$(date -Iseconds)" \
      '{project: $p, owner: $l, key: $k, verdict: "failed", reason: $r, hold: true, at: $at}' >> "$VERDICTS"
    say "skip $project: row un-started, recorded failed: ${out#agent-queue: }"
    return
  fi
  # Another live item works the row (an adopt landing that linked it from its PR's Task: line): the row is that
  # item's, started as it marks it, and its landing closes it. Un-started here it would read free to the next pass.
  if [ "$rc" -eq "$AQ_EX_OWNED" ]; then say "skip $project: row left started: ${out#agent-queue: }"; return; fi
  # A restart claimed nothing, so it un-starts nothing: a second start that lost the race to it would un-start the winner's row.
  if [ -n "$restart" ]; then say "could not queue $project row, left started: $id (its item $id closed $closed, and no fresh one was filed: $out)"; return; fi
  np "$prof" ptask "$project" "${flag[@]}" unstart "$id" >/dev/null 2>&1
  say "could not queue $project row, un-started: $id ($out)"
}

# row_item_tags <tags> <row line> [task] -> the tags with the item tag of each row hashtag that carries one, each
# once; a tag in the row's id comment is not the row's. #requested puts the item in the requested class
# (classes.json); #needs/cluster gives it needs:cluster, which cluster_login_item routes to the machine
# with the cluster login and rbw; #needs/workflow-scope and #needs/lease give their needs: tags the same way.
# An add writes each needs: tag on the row it files (agent-queue file_story), so a row inboxed through the
# outbox keeps it (ar-9651). A `check(alert): ` row is a `red alert` item whichever path promotes it, as
# triage_promote tags it: every red rule (pass_order, is_red, the red brief) reads the tag, and
# alert rows promoted by a fill or by hand sat behind later plain items for hours untagged (ar-8873). A task (the row's
# words and brief) that names .github/workflows may push a workflow change, which GitHub refuses from a gh token with no
# workflow scope, so its item is needs:workflow-scope from its first start (workflow_scope_why): ar-9120 started on
# hp-victus and could not push tests.yml (ar-9127). A requeue is stamped by its PR's files too (stamp_workflow_scope).
row_item_tags() {
  local tags=$1 words=${2%%<!--*} pair t key
  for pair in requested:requested needs/cluster:needs:cluster needs/workflow-scope:needs:workflow-scope needs/lease:needs:lease; do
    [[ " $tags " != *" ${pair#*:} "* && "$words" =~ (^|[[:space:]])#${pair%%:*}([[:space:]]|$) ]] && tags="${tags:+$tags }${pair#*:}"
  done
  # The row's key: its words after its checkbox and any leading #tags (BOARD_TAGS_ERE: `#from/fleet-bench check(alert): ...`).
  key=$words
  [[ "$key" =~ ^-\ \[.\]\  ]] && key=${key:6}
  [[ "$key" =~ $BOARD_TAGS_ERE ]] && key=${key:${#BASH_REMATCH[0]}}
  if [[ "$key" == 'check(alert): '* ]]; then
    for t in red alert; do [[ " $tags " == *" $t "* ]] || tags="${tags:+$tags }$t"; done
  fi
  [[ "${3:-}" != *".github/workflows"* || " $tags " == *" needs:workflow-scope "* ]] || tags="${tags:+$tags }needs:workflow-scope"
  printf '%s\n' "$tags"
}

# stranded_merged <profile> <project> <lane> <key> <line> -- a row adopt-prs filed, titled (`notes row parse`, the
# grammar's home) "land or close stranded PR <owner>/<repo>#<N>", whose PR the forge reads MERGED, and whose merge
# commit is proven on the default branch as reap proves an item's (merge_proof), is closed done with that commit as
# proof, and succeeds, so promote starts nothing: ar-9348 was promoted 3.5h after its PR merged and a session started
# only to record it (ar-9574). Any other state, a read or proof that fails, or a close the board refuses, fails with a
# log line, so the row promotes as before.
stranded_merged() {
  local MERGE_PROOF_REMOTE=origin prof="$1" project="$2" lane="$3" key="$4" ref dir info state oid flag=() out r frc
  local ere='^land or close stranded PR ([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+)[[:space:]]*$' title ok
  [[ "$5" == *"land or close stranded PR "* ]] || return 1
  IFS=$'\t' read -r _ _ title ok < <(r=${5%%<!--*} && printf '%s\n' "${r//$'\n'/ }" | notes row parse 2>/dev/null)
  [ "$ok" = 1 ] && [[ "$title" =~ $ere ]] || return 1
  ref=${BASH_REMATCH[1]} dir=$(so_pr_dir "$ref" "$project")
  info=$(so_pr_view "$ref" "$dir" "$PR_STATE_JSON" "$PR_STATE_JQ" 2>/dev/null) && [ -n "$info" ] ||
    { logline "promote $project $key: its stranded PR $ref could not be read, so it promotes"; return 1; }
  read -r state oid _ <<<"$info"; oid=${oid#-}
  [ "$state" = MERGED ] || return 1
  proof_remote "$dir"; frc=$?
  if [ -z "$oid" ]; then out='no merge commit'
  elif [ -z "$dir" ] || [ "$frc" = 2 ]; then out="no checkout of $ref to prove it on"
  elif [ "$frc" -gt 2 ]; then out="which remote $dir lands on could not be read (so_forge_remote rc $frc)"
  elif ! r=$(merge_proof_branch "$dir"); then out="no $MERGE_PROOF_REMOTE branch to prove on in $dir"
  elif ! out=$(merge_proof "$dir" "${ref##*#}" "$r" "$oid" 2>&1); then :
  else
    [ "$lane" = agent ] && flag=(--owner agent)
    out=$(np "$prof" ptask "$project" "${flag[@]}" done "$key" --proof "pr:$ref commit:${oid:0:12}" 2>&1) && {
      candidates_drop "$project" "$lane" "$key"
      logline "closed $project $lane row, its stranded PR already merged: $key ($ref)"
      settle_event "$project" "row closed: stranded PR already merged" --id "$key" --pr "$ref" --sha "$oid"
      # stderr, which every caller shows: cmd_start drops promote's stdout, pull-after logs its stderr.
      printf 'closed %s: %s (PR %s already merged, nothing to promote)\n' "$project" "$key" "$ref" >&2
      return 0
    }
  fi
  logline "promote $project $key: its stranded PR $ref reads merged, but its row did not close ($out), so it promotes"
  return 1
}

# bake_wait <details> <after/<row>>... -> the #at/ tag (`at/YYYY-MM-DD/HHMM`, local time) a row waits on when a
# needs: line in its details asks to start N days after the fix it waits on merged (`needs: ... start no
# sooner than 2 days after its merge`): the latest close of those rows' ok items (slug the row id, as
# promote files them; the close comes minutes after the merge) plus N days. Prints nothing when no needs:
# line asks it, that time has passed, or none of them closed ok (a row ticked by hand, an item pruned): with no merge time to count from, the gate that cleared decides, as
# before. N is read in base 10, so `08 days` is eight, never a bad octal. Why: the #after/ alone
# cleared at the close, so ar-9045, a check of two days of runs after ar-9044's #5667, started 3 h after
# it and the human returned it with #at/ by hand (ar-9405).
bake_wait() {
  local details="$1" n g fin s t=0 now; shift
  n=$(grep -iE '^[[:space:]]*(- )?needs:' <<<"$details" | grep -oiE '[0-9]+ days? after [^.;]*merge' | awk 'NR == 1 { sub(/[^0-9].*/, ""); print }')
  [ -n "$n" ] || return 0
  now=$(date +%s)
  for g in "$@"; do
    fin=$(agent-queue show "${g#after/}" --json 2>/dev/null | jq -r 'select(.status == "ok") | .finished // empty' 2>/dev/null)
    [ -n "$fin" ] && s=$(date -d "$fin" +%s 2>/dev/null) || continue
    [ "$s" -le "$t" ] || t=$s
  done
  [ "$t" -gt 0 ] || return 0
  t=$(( t + 10#$n * 86400 ))
  [ "$t" -gt "$now" ] || return 0
  # Rounded up to the minute the tag can name, so it never clears before the wait is over.
  date -d "@$(( t + 59 ))" +at/%Y-%m-%d/%H%M
}

# promote_wait <profile> <project> <lane flag> <key> <cleared gate>... -- promote's skip (exit 1) for a row whose
# needs: line asks N days after the fix its cleared #after/ waits on merged: an #at/ (bake_wait) takes that gate's
# place on the row, so the row waits that long past the close. Only `start --now` (START_NOW) passes it: a plain hand start waits, as on any #at/.
promote_wait() {
  local prof="$1" project="$2" flag="$3" key="$4" g afters=() brm=() bake; shift 4
  for g in "$@"; do [[ "$g" != after/* ]] || afters+=("$g") brm+=(--remove "$g"); done
  [ "${#afters[@]}" -gt 0 ] || return 0
  bake=$(bake_wait "$(promote_feed 2>/dev/null | jq -r --arg p "$project" --arg k "$key" \
    'first(.rows[]? | select(.project == $p and .id == $k) | .details // [] | join("\n")) // empty' 2>/dev/null)" "${afters[@]}")
  [ -n "$bake" ] || return 0
  # shellcheck disable=SC2086 # $flag is promote's lane flag: two words (--owner agent) or none
  np "$prof" ptask "$project" $flag tag --add "$bake" "${brm[@]}" "$key" >/dev/null 2>&1 ||
    { say "skip $project: $key waits until #$bake (its needs: line), but that tag could not go on its row"; return 1; }
  say "skip $project: $key waits until #$bake: its needs: line asks that long after ${afters[*]#after/} merged"
  return 1
}

# promote <row> <tags> <task> [repeat] [mode] -- claim the open row on its board, then add it to the queue
# under its id, at the row's priority (as a plan item for mode plan); a row that cannot be added is un-started again. The start stamps an id
# on a row with none; a row still without one (its project has no code) is refused, since nothing
# could join an item to it. The new item's slug is left in PROMOTED. A row with a gate not yet clear
# (load_gates) is refused before the start, the human's Start too: the gate is the row's own word that
# it waits. One exception: `start --now` (START_NOW, set by cmd_start alone, never a fill) takes a
# pending #after/ as clear and logs it, since an order between rows is not a decision; an ask, rbw,
# hold or dead gate still refuses. A parent and an off project's row are refused the same way (row_start_gate). The cleared ones go onto the item as its queue tags (an ask: one is what ask_decisions
# reads), all but a time of day, which would hold the item again the next morning; once the item is
# queued their hashtags come off the row. A hand start (PROMOTE_RESTART, cmd_start alone) also takes a row
# left started by its own item that closed cancelled or failed (row_restart), filing a fresh item, never claiming it again;
# so does promote --restart (triage), of one whose item closed ok with no PR too (ar-4654), but never a plan
# row's: its add --plan --repeat would re-queue the phases that landed. PROMOTE_TYPE overrides the type the item takes
# from the row's words (route_rows files a shaping item as check, whose exit is report, ar-8837); a plan row ignores it.
promote() {
  local c="$1" tags="$2" task="$3" repeat="${4-}" qmode="${5-}" prof project lane key area line out id slug flag=() rc=0 g q gwait gates=() rm=() htags=() passed=() restart='' closed=''
  prof=$(jq -r .profile <<<"$c"); project=$(jq -r .project <<<"$c"); lane=$(jq -r .owner <<<"$c")
  key=$(jq -r .key <<<"$c"); area=$(jq -r '.area // empty' <<<"$c")
  ! promote_held "$project" "$key" "$(jq -r '.text // empty' <<<"$c")" || return 1; [ "$lane" = agent ] && flag=(--owner agent)
  line=$(row_line "$prof" "$project" "$lane" "$key")
  [ -n "$line" ] || { say "skip $project: $key is not on the $lane board"; return 1; }
  # A hand start (cmd_start, PROMOTE_RESTART) of a row left started after its item closed cancelled or
  # failed, before reap's settle_row hands it back, files a fresh item for it (ar-5932).
  if [[ "$line" != '- [ ]'* ]]; then
    [ -n "${PROMOTE_RESTART:-}" ] && [[ "$line" == '- [/]'* ]] && restart=$(row_restart "$project" "$line" "$repeat") ||
      { say "skip $project: ${restart:-row no longer open: $key}"; return 1; }
    read -r restart closed <<<"$restart"
  fi
  stranded_merged "$prof" "$project" "$lane" "$key" "$line" && return 1
  mapfile -t htags < <(grep -oE '(^|[[:space:]])#[A-Za-z0-9_./-]+' <<<"${line%%<!--*}" | sed 's/^[[:space:]]*#//')
  gates_reread "${htags[@]}" || { say "skip $project: $GATE_ERR, so its gates cannot be read: $key"; return 1; }
  for g in "${htags[@]}"; do
    # A returned hold:'s desk class rides as #desk/<class> (agent-queue pending_gates): back on the item, off the row.
    case "$g" in desk/?*) tags="${tags:+$tags }desk:${g#desk/}" rm+=(--remove "$g"); continue ;; esac
    [ -z "${GATE_ST[$g]+x}" ] || gates+=("$g")
  done
  if [ "${#gates[@]}" -gt 0 ]; then
    if [ -n "${START_NOW:-}" ]; then
      for g in "${gates[@]}"; do
        [[ "$g" == after/* && "${GATE_ST[$g]}" == pending ]] || continue
        GATE_ST[$g]=clear passed+=("#$g")
      done
    fi
    gwait=$(gate_wait "${gates[*]}" "$key")
    [ -z "$gwait" ] || { say "skip $project: $key $gwait"; return 1; }
    [ "${#passed[@]}" = 0 ] || logline "human start past ${passed[*]}: $project $key"
    [ -n "${START_NOW:-}" ] || promote_wait "$prof" "$project" "${flag[*]}" "$key" "${gates[@]}" || return 1
    for g in "${gates[@]}"; do
      rm+=(--remove "$g")
      for q in ${GATE_Q[$g]:-}; do [[ "$q" == at:[0-9][0-9]:* ]] || tags="${tags:+$tags }$q"; done
    done
  fi
  # An epic is never one item: it is taken on by its path (take_epic), its row left open.
  if [ "$(row_kind "$line")" = epic ]; then
    PROMOTED='' EPIC_TOOK=''
    take_epic "$prof" "$project" "$key" "$repeat" || return 1
    [ "${#rm[@]}" = 0 ] || np "$prof" ptask "$project" "${flag[@]}" tag "${rm[@]}" "$key" >/dev/null 2>&1 ||
      say "take $key: taken, but its cleared gates (${gates[*]}) are still on its row"
    return 0
  fi
  row_start_gate "$project" "$key" "$line" || return 1
  if [ -n "$restart" ]; then
    id=$restart
  else
    out=$(np "$prof" ptask "$project" "${flag[@]}" --exact start -- "$line" 2>&1) ||
      { say "skip $project: could not start row: $key ($out)"; return 1; }
    id=$(sed -n 's/^  id://p' <<<"$out")
    [ -n "$id" ] || [[ "$line" != *"id:$key "* ]] || id=$key
  fi
  if [ -z "$id" ]; then
    np "$prof" ptask "$project" "${flag[@]}" --exact unstart -- "- [/]${line#- \[ \]}" >/dev/null 2>&1
    say "skip $project: row has no id and start gave it none (no code in project-map.json?), un-started: $key"
    return 1
  fi
  # The row's words are the item's title: no checkbox, id comment or #tags.
  local title board brief rest=''
  title=$(sed -E 's/^- \[.\] //; s/<!--[^>]*-->//g; s/(^| )#[A-Za-z0-9_/:.-]+//g; s/ +$//' <<<"$line")
  # The row is the task's record (QUEUE.md): the item's body is the task's first line, the row's brief, then
  # the rest of the task, a snapshot. A brief the task already carries (a --brief from the row) is not repeated.
  board=$(promote_feed) || say "promote $id: notes board --json failed, so the item has no brief from its row"
  brief=$(jq -r --arg p "$project" --arg k "$id" \
    'first(.rows[]? | select(.project == $p and .id == $k) | .details // [] | join("\n")) // empty' <<<"$board" 2>/dev/null)
  if [ -n "$brief" ] && [[ "$task" != *"$brief"* ]]; then
    [[ "$task" != *$'\n'* ]] || rest=$'\n'"${task#*$'\n'}"
    task="${task%%$'\n'*}"$'\n'"$brief$rest"
  fi
  tags=$(row_item_tags "$tags" "$line" "$task")
  tags=$(pr_rule_tags "$project" "$lane" "$key" "$tags")
  # A row an open sprint holds is a `sprint` item, whichever path promotes it: the queue order reads the tag.
  sprint_rows_ready
  [ "$(row_sprint "$project" "$key")" != 0 ] || [[ " $tags " == *" sprint "* ]] || tags="${tags:+$tags }sprint"
  # A #requested row's created date rides as `asked:`, what a fresh ask is measured from (ASK_JQ).
  # And whose words its #requested is rides as `asker:` (asker_map), which human_ask reads.
  local asked='' asker=''
  if [[ " $tags " == *" requested "* ]]; then
    asked=$(jq -r --arg p "$project" --arg k "$id" \
      'first(.rows[]? | select(.project == $p and .id == $k) | .since // empty) // empty' <<<"$board" 2>/dev/null)
    asker_map; asker=$(row_asker "$id")   # the map read here, so the subshell inherits it
  fi
  # A plan row (agent-queue add --plan from a session that may not queue; its brief names the plan,
  # plan_row_plan) is queued as the plan's chain, one session a phase, never one session for all of
  # them: the row goes on the plan's rows: line and stays started until agent-land closes it with
  # the last phase. A --mode plan start keeps the one plan item it asked for.
  local plan='' gone=''
  [ -n "$qmode" ] || plan=$(plan_row_plan "$brief") || plan=''
  # A plan row whose plan is gone is refused by name, never queued as one session for every phase.
  [ -z "$plan" ] || [ -f "$plan" ] || gone="agent-queue: its plan $plan is gone, so its phases cannot be queued"
  [ -z "$plan" ] || [ "$closed" != ok ] || { say "skip $project: $key is a plan row whose item $id closed ok, so it is not restarted"; return 1; }
  # AGENT_QUEUE_START=0 for every caller: add starts only a plan item itself, and each caller of
  # promote starts what it promoted (cmd_start) or leaves it queued for a pass, so add never must.
  if [ -n "$gone" ]; then
    out=$gone rc=1
  elif [ -n "$plan" ]; then
    out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$project" --priority "$(row_priority "$line" "$project")" \
        --from "board:$project:$id" ${tags:+--tags "$tags"} ${repeat:+--repeat} 2>&1) || rc=$?
  else
    out=$(AGENT_QUEUE_START=0 agent-queue add --project "$project" --priority "$(row_priority "$line" "$project")" --from "board:$project:$id" --slug "$id" \
        ${qmode:+--mode "$qmode"} ${title:+--title "$title"} ${tags:+--tags "$tags"} ${repeat:+--repeat} -- "$task" 2>&1) || rc=$?
  fi
  if [ "$rc" -ne 0 ]; then promote_refused; return 1; fi
  # The `<state> <slug> -> <file>` line, not the first: a warning on add's stderr may come before it.
  # A chain prints one such line a phase, `held` for each phase it filed on its own row: its first
  # queued phase is what was promoted, and it works its own story row, not this one.
  slug=$(awk '$1 == "queued" && $3 == "->" { print $2; exit }' <<<"$out"); PROMOTED=$slug
  candidates_drop "$project" "$lane" "$key"
  [ -n "$plan" ] || agent-queue set "$slug" "owner=$lane" ${prof:+"profile=$prof"} ${area:+"area=$area"} ${asked:+"asked=$asked"} ${asker:+"asker=$asker"} ${PROMOTE_MODEL:+"model=$PROMOTE_MODEL"} ${PROMOTE_TYPE:+"type=$PROMOTE_TYPE"} >/dev/null
  # A chain's phases each carry the row's tags, #requested included, so each carries its asker too.
  if [ -n "$plan" ] && [ -n "$asker" ]; then
    local s
    for s in $(awk '$1 == "queued" && $3 == "->" { print $2 }' <<<"$out"); do agent-queue set "$s" "asker=$asker" >/dev/null; done
  fi
  [ "${#rm[@]}" = 0 ] || np "$prof" ptask "$project" "${flag[@]}" tag "${rm[@]}" "$id" >/dev/null 2>&1 ||
    say "promote $id: queued, but its cleared gates (${gates[*]}) are still on its row"
  ! to_agent_lane "$prof" "$project" "$id" "promote $id: queued" "$lane" || lane=agent
  promoted_log "$project" "$lane" "$id" "$slug" "${title:-$key}" "$tags" "$plan"; echo "queued $project: $id"
}

# to_agent_lane <profile> <project> <id> <what> <owner> -- a human-owned row that is now agent work (queued by promote, or
# answered by the human) becomes the agent's, its id kept: `ptask owner` retags it #owner/agent in place on the project's one
# sheet and re-points an active item's owner (agent-queue rehome), so no agent works a human row and the H count holds only
# what waits on the human (ar-7495, ar-7683). <owner> is the row's `owner` as `notes board --json` reads it; a row the agent
# owns already is left as it is. A row notes will not retag stays as it is, said as "<what>, but ..."; exit 1.
to_agent_lane() {
  [ "$5" = human ] || return 0
  np "$1" ptask "$2" owner "$3" agent >/dev/null 2>&1 </dev/null && return 0
  say "$4, but notes would not retag $3 #owner/agent"
  return 1
}

# promoted_log <project> <lane> <id> <slug> <title> <tags> [plan] -- a promoted row's two records: the promote
# stage's step on the chain log (flow.json; P5's pipeline view counts promotions there) and the activity line.
# A chain that filed every phase on its own row queued nothing (no slug), so it promoted nothing here.
promoted_log() {
  local project=$1 lane=$2 id=$3 slug=$4 title=$5 tags=$6 plan=${7-}
  [ -z "$slug" ] || promote_event promoted "$project" "$title" --id "$id" --item "$slug" --to queued ${plan:+--why "the chain of $(basename "$plan")"}
  if [ -n "$plan" ]; then logline "filed the chain of $(basename "$plan") from $project $lane row${tags:+ ($tags)}: $id${slug:+, first item $slug}"
  else logline "filled queue item $slug from $project $lane row${tags:+ ($tags)}: $id"; fi
}

# cmd_promote --project P [--profile X] [--agent] [--restart] [--model M] [--tags T] (--raw LINE | --row ID) -- queue one row as the
# human saw it: the Board tab's Start. A row that changed since, or is already started, is refused. --row reads the line
# by its id: the door `agent-queue add --row` names when it refuses an add that is not --running (ar-7240). No load
# gate: the item starts like any board item (a row gate not yet clear refuses it, promote, as does an off project, --restart too). Who runs it
# is the add's caller (agent-panel caller): a machine or a session under fleet-dispatch adds as dispatch's own
# pull does, as fleet-triage triage's reds do, and so does a one-shot the human started, on its item; the human
# with no item is a hand start.
# --model pins the item's model (claude_pin), as triage pins its escalation of a red to Opus.
# --restart also takes a started row its own closed item left with no live one (row_restart): triage's
# retry of a red whose last fix closed with no merge.
cmd_promote() {
  local project='' prof='' lane=human raw='' id='' tags='' board key PROMOTE_MODEL='' PROMOTE_RESTART='' PROMOTE_TYPE='' PROMOTE_HAND=1   # promote() reads them; local, so they hold for this call alone
  while [ $# -gt 0 ]; do
    case "$1" in
      --agent) lane=agent; shift; continue ;;
      --restart) PROMOTE_RESTART=1; shift; continue ;;
      --project | --profile | --raw | --row | --tags | --model) [ $# -ge 2 ] || { say "promote: $1 needs a value"; return 2; } ;;
      *) say "promote: unknown argument: $1"; return 2 ;;
    esac
    case "$1" in --project) project=$2 ;; --profile) prof=$2 ;; --raw) raw=$2 ;; --row) id=${2,,} ;; --tags) tags=$2 ;; --model) PROMOTE_MODEL=$2 ;; esac
    shift 2
  done
  [ -n "$project" ] && [ -n "$raw$id" ] || { say "promote: --project and one of --raw or --row are required"; return 2; }
  [ -z "$raw" ] || [ -z "$id" ] || { say "promote: give --raw or --row, not both"; return 2; }
  if [ -n "$id" ]; then
    raw=$(row_line "$prof" "$project" "$lane" "$id") key=$id
    [ -n "$raw" ] || { say "promote: $id is not on the $project $lane board"; return 1; }
  else
    board=$(rows "$prof" "$project" "$lane" all)   # every release, as row_line and the triage board read
    key=$(R="$raw" awk -F'\t' 'substr($0, length($1) + 2) == ENVIRON["R"] { print $1; exit }' <<<"$board")
    [ -n "$key" ] || { say "promote: not on the $project $lane board as given, so it changed: $raw"; return 1; }
  fi
  promote "$(jq -cn --arg profile "$prof" --arg project "$project" --arg lane "$lane" --arg key "$key" \
    '{profile: $profile, project: $project, owner: $lane, key: $key}')" "$tags" "$(sed 's/^- \[.\] //' <<<"$raw")" repeat
}

# cmd_pull_after <row id> -- the open board rows gated #after/<row id>, pulled the moment that row's item
# closed ok (agent-queue pull_after), so a plan's next phase takes the slot the closing session frees and
# waits for no pass. Each is promoted as a pass would (its other gates still hold it: promote); a row it
# could not queue gets a log line. An urgent or high one started at once (start --item); a low one waits for a
# pass in its turn (agent-queue waits_turn). The row it waited on may still read open (an item with a PR
# closes its row at the merge, after this move), so its after/ counts clear here: the ok close is the
# proof. Under the promote hold (stage_held) nothing is pulled; under the dispatch hold the rows are queued
# and none started, as --queue-only does.
# --queue-only (agent-queue under AGENT_QUEUE_START=0, the shepherd's idle close) queues the rows and
# starts none.
cmd_pull_after() {
  local id='' board c pri err rc queue_only='' a
  for a in "$@"; do
    case "$a" in
      --queue-only) queue_only=1 ;;
      -*) say "pull-after: unknown argument: $a"; return 2 ;;
      *) id=$a ;;
    esac
  done
  [ -n "$id" ] || { say "usage: fleet-dispatch pull-after [--queue-only] <row id>"; return 2; }
  local held
  if held=$(stage_held promote); then say "pull-after $id: promote is held, so the rows after it stay on the board (${held#held: })"; return 0; fi
  # The dispatch hold stops starts only: the rows are queued and the pass after its release starts them.
  ! stage_held dispatch >/dev/null || queue_only=1
  board=$(notes board --json 2>/dev/null) || { say "pull-after $id: notes board --json failed, so a pass promotes the rows after it"; return 1; }
  load_gates
  GATE_ST[after/$id]=clear
  err=$(scratch_mktemp) || return 1
  # The rows come on fd 3, so nothing the body runs can read them: on stdin, the first start ate every
  # row after it (2026-11-20: ar-4071 behind ar-4069, chain-after-stuck). The start also gets
  # </dev/null, as in restore_world, so it never reads the closing session's stdin, and 3<&-, so the
  # session it launches does not keep the row pipe.
  while IFS= read -r -u 3 c; do
    [ -n "$c" ] || continue
    PROMOTED=''
    # Its reason goes to the log too: the closing session's stderr is gone once it ends.
    rc=0; promote "$c" "" "$(jq -r .raw <<<"$c" | sed 's/^- \[.\] //')" 2>"$err" || rc=$?
    cat "$err" >&2
    [ "$rc" = 0 ] || { logline "pull-after $id: row $(jq -r .key <<<"$c") was not queued: $(tail -n 1 "$err" | sed 's/^fleet-dispatch: //')"; continue; }
    # A plan row whose chain filed every phase on its own row queued nothing to start.
    [ -n "$PROMOTED" ] || continue
    [ -z "$queue_only" ] || continue
    pri=$(agent-queue show "$PROMOTED" --json 2>/dev/null | jq -r '.priority // empty')
    # Normal and low wait for a pass, as at agent-queue add (waits_turn): only urgent and high jump.
    case "$pri" in normal|low) say "pull-after $id: $PROMOTED is $pri priority, so a pass starts it in its turn"; continue ;; esac
    cmd_start --item "$PROMOTED" </dev/null 3<&- || say "pull-after $id: $PROMOTED could not start now, so it stays queued for a pass"
  done 3< <(jq -c --arg g "after/$id" '.rows[]? | select(.state == "open" and .id != null and ((.tags // []) | index($g)))
    | {profile: (.profile // ""), project, owner, key: .id, raw: (.raw // .text // "")}' <<<"$board")
  rm -f "$err"
  return 0
}

# pull_closed_after -- pull-after --queue-only each row id an #after/ gate waited on at the last pass that
# reads clear now. A row closed with no queue item (the human's answer, a session's notes ptask done) runs
# no agent-queue pull_after, so its rows waited for a pass to rank them, a low one for good (2026-11-20:
# ar-2099 behind ar-1969 until a hand pull-after, ar-4129). A row an item closed ok had its rows pulled
# then, and they are no longer open, so none is pulled twice. The pass's own start takes what this queues.
# Reads load_gates (a gate keyed @<row> is a grant, not an order); a failed read leaves the file as it was.
pull_closed_after() {
  [ -z "$GATES_FAILED" ] || return 0
  local g id now=''
  for g in "${!GATE_ST[@]}"; do
    [[ $g == after/?* && $g != *@* && ${GATE_ST[$g]} == pending ]] && now+="${g#after/}"$'\n'
  done
  if [ -f "$AFTER_PENDING" ]; then
    while IFS= read -r id; do
      [ -n "$id" ] && [ "${GATE_ST[after/$id]:-}" = clear ] || continue
      cmd_pull_after --queue-only "$id" </dev/null || say "pull_closed_after: pull-after $id failed, so a pass ranks the rows after it"
    done <"$AFTER_PENDING"
  fi
  printf '%s' "$now" >"$AFTER_PENDING.tmp" && mv "$AFTER_PENDING.tmp" "$AFTER_PENDING"
}

# release_waiting -- each open row in a sheet's Waiting whose gates all read clear moves whole to the top of
# its Tasks (agent-queue release-waiting, which judges the gates as `gate` does), once, before picks reads the
# board, so this pass ranks it. A row any gate still holds stays in Waiting. Skipped when the gates could not be read.
release_waiting() {
  [ -z "$GATES_FAILED" ] || return 0
  agent-queue release-waiting </dev/null || say "release_waiting: agent-queue release-waiting exited $?, so a Waiting row whose gates cleared waits a pass"
}

# take_approved_rows -- an open human-owned row (its #owner/ tag, else the human's; not an epic or a parent) whose gates all read clear and that
# carries one naming its answer, #ask/<id>/<option>, is agent work now: the human picked that option, so it
# becomes the agent's on the pass that sees it (`notes ptask <p> owner <id> agent`, same id, its #ask gate
# kept), whatever the queue's room, and picks starts it there as the committed work a cleared gate makes it. A
# bare #ask/<id> clears on any answer, so it approves nothing. A current skip naming a capabilities.md key
# (physical, pay, ...) keeps it the human's: an answer settles a decision, not an act only the human can do. So
# does a row on the human-merge list (t3_skip_into), whose merge is the human's, and a row of a project
# before dev or off (exits_eligible), as its agent rows would. On 2026-12-03 nine rows of one app the human
# answered take-all on 12-01 still sat on their sheet, and on 12-05 fourteen did, behind a full queue (ar-7495).
take_approved_rows() {
  [ -z "$GATES_FAILED" ] && ! stage_held promote >/dev/null || return 0
  local board elig id tags c g gs ok rows v keys d raw pj prof sh why skip
  board=$(promote_feed) || { say "take_approved_rows: notes board --json failed, so a later pass takes the approved rows"; return 0; }
  elig=$(exits_eligible)
  # bounded: a number, flag or timestamp
  rows=$(jq -r --argjson elig "$elig" '[.rows[]? | select(.state != "done") | .parent // empty] as $par
    | .rows[]? | select(.owner == "human" and .state == "open" and .id != null and .type != "epic" and ((.id as $i | $par | index($i)) | not))
    | select(.project as $p | $elig | index($p))
    | ((.tags_cased // .tags // []) | map(select(startswith("ask/")))) as $a | select($a | length > 0)
    | "\(.id)\t\((.tags_cased // .tags // []) | join(" "))\t\({profile: (.profile // ""), project, owner, raw: (.raw // .text // "")} | tojson)"' <<<"$board")
  [ -n "$rows" ] || return 0
  v=$(latest_verdicts)
  keys=$(capability_keys "$DISPATCH_CAPABILITIES_DOC" | jq -Rsc 'split("\n") | map(select(length > 0))')
  while IFS=$'\t' read -r -u 3 id tags c; do
    raw=$(jq -r .raw <<<"$c"); pj=$(jq -r .project <<<"$c"); prof=$(jq -r .profile <<<"$c"); sh=$(jq -r .owner <<<"$c")
    t3_skip_into skip "$raw"; [ -z "$skip" ] || continue
    gs='' ok=''
    for g in $tags; do
      [ -n "${GATE_ST[$g]+x}" ] || continue
      gs+=" $g"; [[ $g != ask/?*/?* ]] || ok=1
    done
    [ -n "$ok" ] && [ -z "$(gate_wait "$gs" "$id")" ] || continue
    d=$(jq -c --arg p "$pj" --arg k "$id" --arg l "$(row_sig "$raw")" 'select(.project == $p and .key == $k and .line == $l)' <<<"$v" | tail -n 1)
    why=$(jq -r --slurpfile keys <(printf '%s\n' "$keys") 'if .verdict == "skip" and .agent_only != true and ((.capability // "") as $c | $c != "" and ($keys[0] | index($c)) != null)
      then "the judge names capability: \(.capability), which only the human can do" else empty end' <<<"${d:-null}")
    if [ -n "$why" ]; then logline "take_approved_rows: human row $id stays on the sheet: $why"; continue; fi
    ! to_agent_lane "$prof" "$pj" "$id" "take_approved_rows: human row $id is answered" "$sh" ||
      logline "take_approved_rows: human row $id is answered, now #owner/agent on $pj"
  done 3<<<"$rows"
}

# fill_wake_mtime -> the mtime of DISPATCH_PROMOTE_WAKE, the board-save flag agentctl-inbox-triage --watch writes.
fill_wake_mtime() { stat -c %y "$DISPATCH_PROMOTE_WAKE" 2>/dev/null; }

# fill_wake -- `fill --wake`, run by agentctl@fleet-promote (fleet-promote.path) on each board save: the pass's
# top-up (top_up_fill) on the event, so a row that turns ready is queued in about a minute, not at the next
# timed pass; that pass stays as the resync. Never under the pass's .lock: a kick that finds it held stands
# down (cmd_kick). Its own .promote keeps one at a time, judge_once's .judge keeps it off the pass's judge,
# and agent-queue add refuses a second live item for a row. PathChanged= drops a save that lands while the
# unit runs, so a save during a round gets one more, DISPATCH_PROMOTE_ROUNDS at most; the pass reads one later.
fill_wake() {
  local fd seen round=0 promoted=0
  mkdir -p "$DIR"; exec {fd}>"$DIR/.promote"
  if ! flock -n "$fd"; then
    fill_wake_outcome NOOP "promote: another promote is running"; return 0
  fi
  while [ "$round" -lt "$DISPATCH_PROMOTE_ROUNDS" ]; do
    round=$((round + 1)) seen=$(fill_wake_mtime)
    local JUDGE_RC='' FILLED=0 FILL_DRAINED='' FILL_HELD=''   # this round's, read by the fill it calls
    local trc=0; top_up_fill || trc=$?
    case $trc in
      0) ;;
      2) fill_wake_outcome FAILED "promote: the queue's runnable items could not be read, so no row was promoted"; return 1 ;;
      *) fill_wake_outcome FAILED "promote: the judge failed (${JUDGE_WHY:-no reason given}), so no row was promoted"; return 1 ;;
    esac
    promoted=$((promoted + FILLED))
    [ -z "$FILL_HELD" ] || { fill_wake_outcome NOOP "promote: $FILL_HELD"; return 0; }
    [ "$(fill_wake_mtime)" != "$seen" ] || break
  done
  if [ "$promoted" -gt 0 ]; then fill_wake_outcome WORKED "promote: $promoted row(s) queued on a board save"
  else fill_wake_outcome NOOP "promote: a board save queued no row"; fi
}

# fill_wake_outcome <verdict> <words> -- the fleet-promote unit's own outcome, never the pass's (settle, KICK); by hand
# it publishes nothing (proof_runner_outcome).
fill_wake_outcome() {
  say "fill --wake: $2"
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  proof_runner_outcome "$1" "$2" 2>/dev/null || true
}

# cmd_fill [--dry-run] [--json] [--wake] -- by hand: promote up to DISPATCH_LOW_WATER picks into the queue, no
# gate. --dry-run is the order a pass would promote rows in, with no judge call and no write:
# `ready` rows are day_picks (cached verdicts only, a live area skipped, tier-3 rows included), then
# `unjudged` rows, which no current verdict covers and the next pass judges first. --wake: fill_wake.
cmd_fill() {
  local ready unj dry=0 json='' wake=''
  while [ $# -gt 0 ]; do
    case "$1" in --dry-run) dry=1 ;; --json) json=1 ;; --wake) wake=1 ;; *) say "fill: unknown argument: $1"; return 2 ;; esac
    shift
  done
  load_gates; load_pool_idle   # once, so each subshell of the fill reads the same gates and pools
  if [ -n "$wake" ]; then
    [ "$dry" = 0 ] || { say "fill: --wake takes no --dry-run"; return 2; }
    local DRY=0; fill_wake; return
  fi
  if [ "$dry" = 0 ]; then
    DRY=0; mkdir -p "$DIR"; exec 9>"$DIR/.lock"
    flock -n 9 || { say "fill: another pass is running"; return 0; }
    fill_now "$DISPATCH_LOW_WATER"; return
  fi
  ready=$(day_picks 999)
  unj=$(unjudged_rows)
  local held
  [ -n "$json" ] || ! held=$(stage_held promote) || echo "fill: promote is held, so a fill would promote none of these (${held#held: })"
  if [ -n "$json" ]; then
    { [ -z "$ready" ] || jq -c '. + {state: "ready"}' <<<"$ready"
      [ -z "$unj" ] || jq -c '. + {state: "unjudged"}' <<<"$unj"; }
    return 0
  fi
  [ -n "$ready$unj" ] || { echo "fill: no open row to promote"; return 0; }
  [ -z "$ready" ] || jq -r '"ready     \(.project) (\(.stage)) \(.owner), \(.worker), \(.area), \(.priority): \(.key) [\(.why // "")]"' <<<"$ready"
  [ -z "$unj" ] || jq -r '"unjudged  \(.project) (\(.stage)) \(.owner): \(.key)"' <<<"$unj"
}

# t3_held <project> <key> <row body> [judging] -> rc 0 when the tier-3 gate leaves the row with the human: a tag or
# kind on the human-merge list (t3_skip_into), a skip_words match the auth-pr rule does not take (authpr_row), or the
# human owns it.
t3_held() {
  local skip
  t3_skip_into skip "$3" tags; [ -z "$skip" ] || return 0
  { t3_skip_into skip "$3"; [ -n "$skip" ] && ! authpr_row "$1" "$2" "${3%%<!--*}" "${4:-}"; } || row_human_owned "$3"
}

# t3_rows <judged> [judging] -> the open agent-owned rows on the agent board of every DISPATCH_PROFILES project at stage dev or later (a draft: its stage rollup row and the rows under it, draft_scope)
# that a worker may not take because of tier alone: no tier tag below 3 and not on the human-merge list
# (t3_held), save an auth row authpr_row lets through (judging: unjudged_rows, so the judge sees it). `order` is the
# row's place on its board, newest first; `rank` puts what the human asked for, then observer rows,
# first (cleanup rows rank by kinds.json like any other, in t3_picks).
# A row with a gate not yet clear is left out, as a #plan row is, and one whose gates all cleared is
# `gated` (cmd_candidates); none when the gates could not be read (GATES_FAILED). ONLY_PROJECT: that project alone.
t3_rows() {
  local judged="$1" judging="${2:-}" prof name sheet _v stage draft scope repo key text body t line n x planned dj dsig board gates pidle recs
  local prio priority cleanup sprint uncommitted rsize
  held_load "$judged"
  if ! declare -p DET >/dev/null 2>&1; then
    local -A DET=() PLN=() PAR=() RNK=() FLT=() GAT=() RLD=()
    load_extras
  fi
  [ -z "${GATES_FAILED:-}" ] || return 0
  load_kinds
  # An untagged row on a lane no untagged worker reads is tier 3 by nobody_why_set's same test, so its row_tier says so.
  local untier=''; untagged_reads "$(workers)" agent || untier=3
  for prof in $DISPATCH_PROFILES; do
    while IFS=$'\t' read -r name sheet _v _; do
      [ -n "$name" ] || continue
      [ -z "${ONLY_PROJECT:-}" ] || [ "$name" = "$ONLY_PROJECT" ] || continue
      [ -z "$(off_project "$name")" ] || continue
      ! floor_pass || floor_project "$name" || continue
      stage=$(stage_of "$sheet"); draft=$(stage_scope "$stage") || continue
      repo=$(project_repo_path "$name")
      [ -n "$repo" ] && [ -d "$repo" ] || continue
      pidle=$(pool_idle_of "$name")
      n=0
      board=$(rows "$prof" "$name" agent); scope=${draft:+$(draft_scope "$board")}
      row_kinds_load <<<"$board"
      row_sigs_load <<<"$board"
      recs=''   # one record a row, one jq a board (ROW_RECS_JQ), as cmd_candidates
      while IFS=$'\t' read -r key text; do
        [ -n "$key" ] || continue
        n=$(( n + 1 ))
        case "$text" in '- [ ]'*) ;; *) continue ;; esac
        [ -z "$draft" ] || in_draft_scope "$scope" "$key" || continue
        row_tier_set "$text"; t=$TIER
        [ -z "$t" ] || [ "$t" = 3 ] || continue
        body=${text#- \[ \] }
        t3_held "$name" "$key" "$body" "$judging" && continue   # human-merge (save an auth-pr row), or the human's
        [ -z "${PLN["$name"$'\t'agent$'\t'"$key"]:-}" ] || continue
        row_off_set "$name" "$key" "$text"; [ -z "$OFF" ] || continue
        gates=${GAT["$name"$'\t'agent$'\t'"$key"]:-}
        [ -z "$gates" ] || [ -z "$(gate_wait "$gates" "$key")" ] || continue
        # A gated row starts with no verdict (t3_ready), so only a #tier/3 tag makes one tier 3 here;
        # an untagged one stays with the worker path, where the board worker takes it.
        [ -z "$gates" ] || [ "$t" = 3 ] || continue
        ! floor_pass || floor_row "$name" "$text" "$gates" "$key" || continue
        row_sig_set "$text"; line=$SIG
        x=${DET["$name"$'\t'agent$'\t'"$key"]:-$'0\t""'}
        planned=${x%%$'\t'*} dj=${x#*$'\t'}
        detail_sig_set "$dj"; dsig=$DSIG
        held "$name" agent "$key" "$line" "$dsig" && continue
        prio_text_rank_set "$text"; prio=$PRIO
        cleanup_row_set "$name" "$text"; cleanup=$CLEANUP
        prio_word_set "$prio" "$cleanup"; priority=$PRIORITY
        row_sprint_set "$name" "$key"; sprint=$SPRINT uncommitted=$UNCOMMITTED
        row_size_set "$text"; rsize=$SIZE
        recs+="$key$ROW_US$text$ROW_US$dj$ROW_US$dsig$ROW_US$planned$ROW_US$body$ROW_US$line$ROW_US$prio$ROW_US$priority$ROW_US"
        recs+="$n$ROW_US$rsize$ROW_US$cleanup$ROW_US${RNK["$name"$'\t'agent$'\t'"$key"]:-null}$ROW_US$sprint$ROW_US$uncommitted$ROW_US$gates$ROW_US${t:-$untier}$ROW_RS"
      done <<<"$board"
      [ -z "$recs" ] || jq -Rsc --arg project "$name" --arg stage "$stage" --arg repo "$repo" \
        --arg obs "$DISPATCH_T3_OBSERVER" --arg profile "$prof" --arg pidle "$pidle" \
        "$ROW_RECS_JQ"'rows_recs(
          .[0] as $key | .[1] as $text | (.[2] | fromjson) as $details | .[3] as $dsig | (.[4] | fromjson) as $planned
          | .[5] as $body | .[6] as $line | (.[7] | fromjson) as $prio | .[8] as $priority | (.[9] | fromjson) as $order
          | .[10] as $rsize | (.[11] | fromjson) as $cleanup | (.[12] | fromjson) as $frank | (.[13] | fromjson) as $sprint
          | (.[14] | fromjson) as $uncommitted | .[15] as $gates | .[16] as $rtier
          | {profile: $profile, project: $project, stage: $stage, owner: "agent", key: $key,
            text: $text, repo: $repo, prio: $prio, priority: $priority, tier: 3, row_tier: (if $rtier == "" then null else ($rtier | tonumber) end), line: $line, order: $order, wrank: 0, frank: $frank, row_size: $rsize,
            cleanup: $cleanup, sprint: $sprint, uncommitted: $uncommitted,
            details: $details, dsig: $dsig, planned: ($planned == 1),
            rank: (if ($body | test("(^| )#requested( |$)")) then -1 elif ($body | test($obs; "i")) then 0 else 1 end)}
            + (if $pidle != "" then {pool_idle: $pidle} else {} end)
            + (if $gates != "" then {gated: true, gates: $gates} else {} end))' <<<"$recs"
    done < <(notes --profile "$prof" projects 2>/dev/null)
  done
}

# t3_ready <rows> -> the t3_rows whose verdict, under a policy that still defines its rule and for the row's current
# text, is a `dispatch` the judge read as tier 3, S or M, clear, agent-only and in one area, with that
# area on the row. A dispatch it read as tier 1 or 2 is a day worker's (picks), unless the row's own tier
# (`row_tier`: a #tier/3 tag, a ci/infra type, or untagged where no untagged worker reads the lane) is 3: no day worker takes that row, and policy.md "Tier"
# sends a tier 3 row the judge dispatches to this gate (ar-6987: ar-4224, nc-30, ar-2869 sat 189-645h).
# A `gated` row needs no verdict, as in picks: only a `failed` one (its session died) holds it.
t3_ready() {
  [ -n "$1" ] || return 0
  # bounded: one line per dispatch policy rule; project area names, one per project
  jq -sc --slurpfile triage_queued <(triage_queued_json "$1") --argjson prules "$(policy_rules)" --argjson games "$(game_areas <<<"$1")" --slurpfile v <(latest_verdicts) "$ROW_JQ"'
    ($v | map({key: ([.project, .owner, .key] | tostring), value: .}) | from_entries) as $by
    | .[] | select(triage_queued | not) | . as $c | $by[[.project, .owner, .key] | tostring] as $d
    | if $c.gated == true then select($d == null or $d.verdict != "failed") | . + {area: row_area($d; $games)}
      else
        select($d != null and $d.verdict == "dispatch" and ($d.tier == 3 or $c.row_tier == 3)
          and (eff_size($d) | IN("S", "M")) and $d.clear == true and $d.agent_only == true
          and ($d | usable($prules)) and ($d | holds($c))
          and ($d.area | type) == "string" and $d.area != "")
        | . + {area: row_area($d; $games)} end' <<<"$1"
}

# t3_picks <rows> -> the t3_ready rows a session may take, in RANK_JQ order, as picks ranks the day
# rows they merge with (cleanup first). Each (worker
# tier3) merges behind the red-fix gate (policy.md "Tier"), which item_brief names and agent-land
# enforces.
t3_picks() {
  t3_ready "$1" | jq -sc --arg today "${DISPATCH_TODAY:-$(date +%F)}" "$RANK_JQ$ROW_JQ"'
    map(. + {worker: "tier3", t3rank: [.rank, .prio, (0 - .order)]} | rank_fields($today))
    | rank | .[]'
}
