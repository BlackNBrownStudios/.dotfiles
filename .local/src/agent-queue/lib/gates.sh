# shellcheck shell=bash
# agent-queue lib/gates.sh: Whether a queued item may start: hold_for and every hold it reads (stacked PRs, after: chains, the desk and human presence, rbw, pending asks, nightly, PR state), the tag checks, and the gate verb with its gate lines and grants.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# start_gate <slug> <after> <tags> <verb> <fix> [<item file>] -- a start by hand (add --running, move
# running of a queued item) waits on what holds the item, as the queue does: a live or dead after: or a
# tag gate that is not clear refuses it, naming <fix> (ar-3260). <item file>: the queued item, for
# stack_dependent; none for an add.
# gate: aq-hold-for
start_gate() {
  local HOLD HOLD_DEAD
  hold_for "$2" "$3" "" "${6-}"
  [ -z "$HOLD_DEAD" ] || die "$1 cannot $4: $HOLD"
  [ -z "$HOLD" ] || die "$1 waits on $HOLD, so it cannot $4: $5"
}

# grant_names <id> <text> [<plan>] -> the names an agent-hold grant can give this work, space-separated:
# its row id (or slug), each epic its text names (#of/<id>), and the slug of its plan: <plan> (an item's
# plan: line), else the plan its brief names (a phase brief, PHASE_BRIEF_RE, or a plan row's,
# plan_row_plan). A hold:/#hold/ gate clears for a granted name while the hold stays (agent-hold check
# --for), so a human's narrowing lets the rows of a plan they approved run (ar-5235).
grant_names() {
  local out="$1" p="${3-}" e
  for e in $(grep -oE '(^|[[:space:]])#of/[A-Za-z0-9_.-]+' <<<"$2" | sed 's/.*#of\///'); do
    [[ " $out " == *" $e "* ]] || out+=" $e"
  done
  if [ -z "$p" ]; then
    if [[ "$2" =~ $PHASE_BRIEF_RE ]]; then p="${BASH_REMATCH[3]}"; else p="$(plan_row_plan "$2")"; fi
  fi
  [ -z "$p" ] || out+=" $(basename "$p" .md)"
  printf '%s' "$out"
}

# item_grant_names <item file> -> grant_names of a queue item: its row's id (else its slug), its title
# and brief, its plan: line.
item_grant_names() {
  local f="$1" row
  row="$(item_row "$f")"
  grant_names "${row:+${row#*:}}$( [ -n "$row" ] || fm_get "$f" slug)" "$(fm_get "$f" title)"$'\n'"$(fm_body "$f")" "$(fm_get "$f" plan)"
}

# hold_reason <file> -> why a queued item cannot start yet, or nothing when it can.
hold_reason() {
  local HOLD=""
  hold_for "$(fm_get "$1" after)" "$(fm_get "$1" tags)" "$1"
  [ -z "$HOLD" ] || printf '%s\n' "$HOLD"
}

# after_status <slug> -> sets AST to what an `after:` waits on: empty while the slug has a live item
# (queued, running or waiting), else its latest done status. A re-queued slug is work again, whatever
# done/ holds. A listing answers from its index (index_load, and done_side for the latest done item, picked as
# latest_done picks it); a lone check asks the store.
after_status() {
  AST=""
  if [ -n "${LIST_MEMO_ON-}" ]; then
    [ -n "${QI_LIVE[$1]+x}" ] || AST="${QI_ST[$1]-}"
  elif [ -z "$(find_item "$1")" ]; then
    AST="$(done_status "$1")"
  fi
}

# stack_pr <slug> -> sets STK to the open PR (owner/repo#N) of the live item <slug>, empty when it has
# none: a PR it recorded while open (`open_pr:`, which agent-land sets before the checks, or the `pr:`
# of a --pr-only run) that its forge still reads OPEN. An `after:` on such an item is stacked, not
# held: the dependent starts on that PR's head (fleet-dispatch cmd_start), and agent-land merges it
# only once <slug> closed ok.
stack_pr() {
  local f ref MEMO_V
  STK=""
  f="$(find_item "$1")" || return 0
  case "$(state_of "$f")" in running | waiting | review) ;; *) return 0 ;; esac
  for ref in $(fm_get "$f" open_pr) $(fm_get "$f" pr); do
    [[ "$ref" == */*#* ]] || continue
    memo "pr:$ref" pr_state "$ref"
    [ "$MEMO_V" != OPEN ] || { STK="$ref"; return 0; }
  done
}

# stack_same_checkout <PR ref> <project> -- rc 1 when the PR lives in a repo whose checkout is not the
# project's own: the dependent's worktree is cut in its project's checkout, which holds no commit of
# that PR, so dispatch's start failed on it every pass and the kick runner read red (ar-5124: hc-956
# after hc-955's PR in .dotfiles). The project is the item's, or the add under way's (AQ_ADD_PROJECT); a
# board-row gate (cmd_gate after/<row>) knows none, and the item it promotes is held by this check. Unresolved
# on either side counts as the same: the old behaviour.
# hold_for skips it for a validate item: its author closes only when it lands that PR, so a hold never releases,
# and fleet-dispatch's stack_base cuts its worktree in the PR's repo instead (ar-2940: validate-ask-du3ev0).
stack_same_checkout() {
  local repo proj pdir odir
  [[ "$1" =~ ^[^/]+/([^/#]+)#[0-9]+$ ]] && [ -n "${2-}" ] || return 0
  repo="${BASH_REMATCH[1]}"
  proj="$(project_of_repos_json "$repo" | jq -r '.[]' 2>/dev/null)" && [ -n "$proj" ] || return 0
  pdir="$(project_repo_path "$proj")"; odir="$(project_repo_path "$2")"
  [ -z "$pdir" ] || [ -z "$odir" ] || [ "$pdir" = "$odir" ]
}

# stack_dependent [<item file>] -- the item waiting may stack on its after: item's open PR (hold_for,
# cmd_gate): a plan phase, which builds on its dependency's code (ar-3852), or a `validate` item, which
# reviews its author's open PR before it lands (fleet-dispatch validate, ar-1689). An item file: its
# `plan:` line, its `validate` tag, else its brief (plan_phase_task: a phase promoted from its row). No
# file: the add under way (AQ_ADD_STACKS, which cmd_add sets). A `check` phase (type: check) never
# stacks: it measures what is live, so it holds until its after: item closed ok (ar-8044).
# Any other after: means "once it lands" and holds until that item closed ok. Why: 2026-11-21 a hand `add --after ucp-2567`, running with open
# PR #3076, started its dependent at once on #3076's head, three hours before #3076 merged (ar-4537).
stack_dependent() {
  if [ -n "${1-}" ]; then
    { plan_phase_item "$1" && [ "$(fm_get "$1" type)" != check ]; } || [[ " $(fm_get "$1" tags) " == *" validate "* ]]
  else [ -n "${AQ_ADD_STACKS-}" ]; fi
}

# add_stacks <text> <tags> <title> -- prints 1 when the add under way may stack on its after: item's open PR
# (stack_dependent's no-file case): a --plan phase (AQ_ITEM_PLAN), a validate item, or a phase brief. <title> is its first line.
# A phase whose title is a `check(` row never stacks (is_check_row), so the add-time answer matches the item's `type: check`.
add_stacks() {
  if [[ " $2 " == *" validate "* ]]; then echo 1
  elif ! is_check_row "$3" && { [ -n "${AQ_ITEM_PLAN:-}" ] || plan_phase_task "$1"; }; then echo 1; fi
}

# is_check_row <row text> -- the text is a `check(<area>): ...` row, the one test of a check by its text (gate --all's
# board rows and an add's title), where no parsed type exists. A parse failure of `notes row parse` cannot open it.
is_check_row() { [[ "$1" =~ ^[[:space:]]*check\( ]]; }

# review_stack <item file> <tags> <after> -> sets HOLD_STACK to "<author>=<PR>" when the item is a validate item whose review_pr:
# (cmd_validate's add --pr) is open and whose one after: slug, its author, is live or closed ok; else leaves it.
# It sets rather than prints: hold_for asks it of every item a listing holds, and a fork each cost 1-2 ms (ar-7868).
# hold_for stacks it there, not on the author's own PRs (stack_pr), which miss it once the author closed on
# another PR, or name another repo's open PR first. Why: validate-ar-7557-ff81bbf1, on unity-core-playground#3750
# after ar-7557 closed on home-config#2045, was cut in dotfiles, its project's repo (ar-7583).
review_stack() {
  local ref MEMO_V AST
  local -a a
  read -ra a <<<"$3"
  [ -n "$1" ] && [[ " $2 " == *" validate "* ]] && [ "${#a[@]}" -eq 1 ] || return 0
  ref="$(fm_get "$1" review_pr)"
  [ -n "$ref" ] || return 0
  after_status "${a[0]}"
  case "$AST" in ok | "") ;; *) return 0 ;; esac
  memo "pr:$ref" pr_state "$ref"
  [ "$MEMO_V" != OPEN ] || HOLD_STACK="${a[0]}=$ref"
}

# hold_for <after> <tags> [<file>] [<item file>] -> sets HOLD to hold_reason's answer for these
# header values, HOLD_DEAD to 1 when that hold can never release (cmd_gate reads it), and
# HOLD_STACK to "<slug>=<PR>" for each after: slug that is live with an open PR, when the item waiting
# is a plan phase or validate item (stacked: no hold, stack_dependent). <file> is that item, which also names the human's
# work in a dead hold; <item file> names it for the stack check alone.
# gate: aq-hold-for
hold_for() {
  local after="$1" tags="$2" dep="${4:-${3-}}" tag now stamp nday MEMO_V AST s live="" hold_why
  local -a afters
  HOLD="" HOLD_DEAD="" HOLD_STACK=""; review_stack "$dep" "$tags" "$after"
  # Every slug in after: must have closed ok. The hold names the slugs still live; a dead one wins,
  # since it never releases. A validate item stacked on the PR it reviews (review_stack) waits on none.
  read -ra afters <<<"$after"; [ -z "$HOLD_STACK" ] || afters=()
  for s in "${afters[@]}"; do
    after_status "$s"
    case "$AST" in
      ok) ;;
      "") stack_pr "$s"
        [ -z "$STK" ] || stack_dependent "$dep" || STK=""
        [ -z "$STK" ] || [[ " $tags " == *" validate "* ]] || stack_same_checkout "$STK" "$([ -z "$dep" ] && echo "${AQ_ADD_PROJECT-}" || fm_get "$dep" project)" || STK=""
        if [ -n "$STK" ]; then HOLD_STACK="$HOLD_STACK${HOLD_STACK:+ }$s=$STK"; else live="$live${live:+ }$s"; fi ;;
      # Any other close releases only if that slug is queued again and closes ok: say so, so the
      # list and the hub show a dead hold apart from a live one.
      *) HOLD_DEAD=1 HOLD="after $s closed $AST, dead: it never releases (queue $s again, or set after= without it); who closed it and why: agent-queue show $s"
        # The human's own work is theirs to drop: say so before a cleanup loop tries (cancel_guard).
        [ -z "${3-}" ] || ! human_work "$(fm_get "$3" from)" "$tags" || HOLD+="; a cancel by hand takes --why and --ask <an ask naming it, answered cancel or drop>"
        return ;;
    esac
  done
  # One worktree has one base: two or more open PRs to stack on is a wait, not a start.
  case "$HOLD_STACK" in
    *" "*) for s in $HOLD_STACK; do live="$live${live:+ }${s%%=*}"; done; HOLD_STACK="" ;;
  esac
  [ -z "$live" ] || { HOLD="after $live"; return; }
  [ -n "$tags" ] || return 0
  # AGENT_QUEUE_NOW is HH:MM (today) or YYYY-MM-DDTHH:MM, local time. printf's clock, not date: a
  # listing asks this for every tagged queued item.
  stamp="${AGENT_QUEUE_NOW-}"
  [ -n "$stamp" ] || printf -v stamp '%(%Y-%m-%dT%H:%M)T' -1
  [[ "$stamp" == *T* ]] || { printf -v now '%(%Y-%m-%d)T' -1; stamp="${now}T$stamp"; }
  now="${stamp#*T}"
  # A nightly: hold judges the night of the item's at: date (nightly_pending), else the newest night.
  nday=""
  for tag in $tags; do [[ "$tag" =~ ^at:([0-9]{4}-[0-9]{2}-[0-9]{2})T ]] && nday="${BASH_REMATCH[1]}"; done
  for tag in $tags; do
    case "$tag" in
      at:[0-9][0-9]:[0-9][0-9]) [ "${now/:/}" -ge "${tag//[!0-9]/}" ] || { HOLD="$tag"; return; } ;;
      at:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]) [[ ! "$stamp" < "${tag#at:}" ]] || { HOLD="$tag"; return; } ;;
      pr:?*/?*#[0-9]*)
        memo "$tag" pr_state "${tag#pr:}"
        case "$MEMO_V" in
          MERGED) ;;
          # Closed unmerged, it can never release: say so, so the list and the hub show a dead hold.
          CLOSED) HOLD_DEAD=1 HOLD="$tag closed unmerged, never releases: cancel the item or set its tags without it"; return ;;
          *) HOLD="$tag not merged"; return ;;
        esac ;;
      nightly:?*)
        memo "nightly:${tag#nightly:}@$nday" nightly_pending "${tag#nightly:}" "$stamp" "$nday"
        [ -z "$MEMO_V" ] || { HOLD="$tag ($MEMO_V)"; return; } ;;
      ask:?*)
        memo "$tag" ask_pending "${tag#ask:}"
        [ -z "$MEMO_V" ] || { ! ask_dead "$MEMO_V" || HOLD_DEAD=1; HOLD="$tag ($MEMO_V)${HOLD_DEAD:+, dead: that ask is closed and never releases it; settle-after --all sends it back to its row}"; return; } ;;
      hold:?*)
        # An item that passes on a grant takes no desk turn either: the hold stands for the rest.
        hold_tag "$tag" "${3:-${4-}}" || continue
        [ -z "$hold_why" ] || { HOLD="$tag ($hold_why)"; return; }
        [ -n "${DESK_SCAN-}" ] || desk_wait "${tag#hold:}" "$tags" "${3-}"
        [ -z "$HOLD" ] || return 0 ;;
      # The board form of a gate (at/..., rbw/...) is read by nothing on an item: it holds with the wrong shape of rbw:
      # (ar-6837: ci-truth-p4 carried at/2026-11-30/0900 and started five times before its time).
      at/* | rbw/* | ask/* | pr/* | hold/* | nightly/* | after/* | rbw:*)
        # A tag edited past check_tags into the wrong shape holds rather than starting before its key.
        [[ "$tag" =~ ^rbw:[^/[:space:]]*/[^[:space:]]+$ ]] || { HOLD_DEAD=1 HOLD="$tag (not in the queue form an item's hold is read in, never releases: at:HH:MM, rbw:<folder>/<name>, see agent-queue gate)"; return; }
        # One rbw list a listing or gate call, however many rbw: tags it reads.
        memo rbw rbw_listing
        MEMO_V="$(rbw_pending "${tag#rbw:}" "$MEMO_V")"
        [ -z "$MEMO_V" ] || { HOLD="$tag ($MEMO_V)"; return; } ;;
    esac
  done
}

# gate_queue_tag <board tag> -> sets GQ to the queue tags that gate means (space-separated); returns 1
# when it is no gate. after/ and outbox/ have none: cmd_gate reads the board for them. An ask/<id> naming no option,
# on an ask that offers some, names them all (check_tags wants them named): any answer releases it.
# A new kind also goes in notes-cli's GATE_KINDS (project_tasks/filing.rs), or `ptask edit --text` drops it.
gate_queue_tag() {
  local t="${1#\#}" rest opt
  local -a opts=()
  GQ=""
  case "$t" in
    at/[0-9][0-9][0-9][0-9]) GQ="at:${t:3:2}:${t:5:2}" ;;
    at/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]/[0-9][0-9][0-9][0-9]) GQ="at:${t:3:10}T${t:14:2}:${t:16:2}" ;;
    rbw/?*/?* | rbw//?*) GQ="rbw:${t#rbw/}" ;;
    ask/?*/?*) rest="${t#ask/}"; opt="${rest#*/}"; GQ="ask:${rest%%/*}=${opt//\//+}" ;;
    ask/?*)
      GQ="ask:${t#ask/}"
      while IFS= read -r opt; do
        [ -n "$opt" ] || continue
        opt="${opt%% *}"; opts+=("${opt%[.,;:!]}")
      done < <(ask_options "${t#ask/}")
      [ "${#opts[@]}" -eq 0 ] || GQ+="=$(IFS=+; printf '%s' "${opts[*]}")" ;;
    pr/?*/?*/[0-9]*) rest="${t#pr/}"; GQ="pr:${rest%/*}#${rest##*/}" ;;
    hold/?*) GQ="hold:${t#hold/}" ;;
    nightly/?*/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]) rest="${t#nightly/}"; GQ="at:${rest#*/}T00:00 nightly:${rest%%/*}" ;;
    nightly/?*) GQ="nightly:${t#nightly/}" ;;
    *) return 1 ;;
  esac
}

# gate_board_tag <queue tag> [<day>] -> sets GB to that hold's board gate tag (no #), a nightly: one
# dated <day> (the item's at: date) when given; returns 1 when it has none: no hold tag, or a value a
# hashtag cannot carry (letters, digits and _ . / -, not ending in / - or .).
gate_board_tag() {
  local t="$1" v
  GB=""
  case "$t" in
    at:[0-9][0-9]:[0-9][0-9]) GB="at/${t:3:2}${t:6:2}" ;;
    at:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]) GB="at/${t:3:10}/${t:14:2}${t:17:2}" ;;
    rbw:?*) GB="rbw/${t#rbw:}" ;;
    ask:?*=?*) v="${t#ask:}"; GB="ask/${v%%=*}/${v#*=}"; GB="${GB//+//}" ;;
    ask:?*) GB="ask/${t#ask:}" ;;
    pr:?*#?*) v="${t#pr:}"; GB="pr/${v%#*}/${v##*#}" ;;
    hold:?*) GB="hold/${t#hold:}" ;;
    nightly:?*) GB="nightly/${t#nightly:}${2:+/$2}" ;;
    *) return 1 ;;
  esac
  [[ "$GB" =~ ^[A-Za-z0-9_./-]+$ && "$GB" != *[/.-] ]] || { GB=""; return 1; }
}

# stack_row <row id> -> sets STK to the open PR of the live item working that row (stack_pr) and
# STK_SLUG to its slug; both empty when no live item of that row has one. The caller (cmd_gate)
# declares ROW_LIVE and ROW_LIVE_READ; the live items' rows are read once into it (row_live_load).
stack_row() {
  local s
  STK="" STK_SLUG=""
  row_live_load
  for s in ${ROW_LIVE[$1]-}; do
    STK_SLUG="$s"
    stack_pr "$STK_SLUG"
    [ -z "$STK" ] || return 0
  done
  STK_SLUG=""
}

# row_live_load -- ROW_LIVE[<row id>]: the slugs of the running, waiting and review items working that row
# (item_row's row, read as fm_get reads a header), in that order, from one awk over every live item.
# A gate --all asked item_row of every live item for each open #after/ row: 32 of its 34 s (ar-4911).
row_live_load() {
  [ -z "${ROW_LIVE_READ-}" ] || return 0
  ROW_LIVE_READ=1
  local d f s r
  local -a files=()
  for d in running waiting review; do for f in "$AQ_DIR/$d"/*; do [ -f "$f" ] && files+=("$f"); done; done
  [ "${#files[@]}" -gt 0 ] || return 0
  while IFS=$'\x1f' read -r s r; do
    [ -n "$s" ] && [ -n "${r##*:}" ] || continue
    ROW_LIVE[${r##*:}]+="${ROW_LIVE[${r##*:}]:+ }$s"
  done < <(awk 'function out() { if (on) { r = row; if (r == "" && from ~ /^board:/) r = substr(from, 7); if (r ~ /:/) printf "%s\037%s\n", slug, r } }
    function val(k) { v = substr($0, length(k) + 2); sub(/^ +/, "", v); return v }
    FNR == 1 { out(); on = 1; hd = 1; slug = row = from = ""; gs = gr = gf = 0 }
    !hd { next }
    $0 == "---" { hd = 0; next }
    !gs && index($0, "slug:") == 1 { slug = val("slug"); gs = 1 }
    !gr && index($0, "row:") == 1 { row = val("row"); gr = 1 }
    !gf && index($0, "from:") == 1 { from = val("from"); gf = 1 }
    END { out() }' "${files[@]}" 2>/dev/null)
}

# after_fix <id> -> "; <the gate it should be>" for an #after/ id no board row has, when the id says
# what was meant: a date or a time is an #at/ gate, an agent-ask's id (bare or as ask-<id>) is an #ask/
# gate, and a queue item's slug is #after/ its row. Nothing otherwise. Why: 2026-11-21, ucp-2891 waited
# #after/2026-11-23 and ucp-2786 #after/<a slug>, and starved named both dead with only the generic fix
# (ar-4471); 2026-11-29, ucp-3962 waited #after/ask-EZJJhS and kept queue-starved red (ar-5747).
after_fix() {
  local f row a prev
  if [[ "$1" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then printf '; a date is an at gate: #at/%s/HHMM' "$1"; return; fi
  if [[ "$1" =~ ^[0-9]{4}$ ]]; then printf '; a time is an at gate: #at/%s' "$1"; return; fi
  for a in "$1" "${1#ask-}"; do
    [ "$a" != "${prev-}" ] || continue; prev=$a
    [[ "$a" =~ ^[A-Za-z0-9_-]+$ ]] && [ -n "$(compgen -G "$AQ_ASKS/*/$a.md")" ] || continue
    printf '; %s is an agent-ask, its gate is #ask/%s' "$a" "$a"; return
  done
  f="$(find_item "$1" any)" && [ -n "$f" ] || return 0
  row="$(item_row "$f")"
  [ -n "$row" ] && printf '; %s is a queue item, its row is #after/%s' "$1" "${row#*:}"
  return 0
}

rows_state() {
  local -a more=("$@")
  local i hop
  for ((hop = 0; hop < AQ_GATE_DUP_HOPS && ${#more[@]} > 0; hop++)); do
    rows_state_read "${more[@]}" || return 1
    more=()
    for i in "${RS[@]}"; do [[ "$i" != dup:?* ]] || [ -n "${RS[${i#dup:}]-}" ] || more+=("${i#dup:}"); done
  done
}

# A marker reads dropped by the token notes writes (md::is_dropped): `dropped:`.
rows_state_read() {
  local i st feed lines
  feed="$(board_ids "$@" 2>/dev/null)" && [ -n "$feed" ] || return 1
  lines="$(jq -r '[.rows[]? | select(.id != null)] | group_by(.id)[]
    | map(if .state == "open" or .state == "doing" then "open"
          elif ((.marker // "") | test("(^| )dropped:")) then "dropped"
          elif .dup != null then "dup:\(.dup)" else "done" end) as $s
    | "\(.[0].id)\t\(if any($s[]; . == "open") then "open" elif any($s[]; . == "done") then "done"
        else (($s | map(select(startswith("dup:"))))[0] // "dropped") end)"' <<<"$feed")" || return 1
  while IFS=$'\t' read -r i st; do [ -z "$i" ] || RS[$i]=$st; done <<<"$lines"
}

# gate [--json] (--all | <tag>...) -- each board gate tag clear, pending (why, in hold_for's words) or
# dead (it can never clear: take it off the row, or settle what it names), and any other tag none. after/ and
# outbox/<slug> (pending while a follow-up from that item waits in the outbox or an inbox, outbox_gate) are read by cmd_gate itself.
# after/<row-id> is clear once that row closed done, dead once it was dropped or when no row has that
# id, pending while it is open or the board cannot be read; a dup-closed row reads as the row it was
# folded into. One `notes board --json --id` read (rows_state) and one rbw list serve every tag; --all
# also reads the open board for its tags. --all answers every gate tag on the board's open rows, and
# only those: fleet-dispatch's one call a pass (a board it cannot read fails it). --json: one {tag,
# state, why, queue} line per tag, queue the hold tags it means (gate_queue_tag), which fleet-dispatch
# promote puts on the row's item. With --all, a held hold/ tag also gets a clear line with `row` for each
# open row carrying it that the hold grants (gate_grants). Exit 0 when every gate is clear, else 3.
cmd_gate() {
  local usage="usage: agent-queue gate [--json] (--all | <tag>...)"
  local json="" all="" board="" unread="" t q st why id r via hop rc=0 GQ HOLD HOLD_DEAD stack STK STK_SLUG
  local -a tags=() ids=() held=()
  local -A RS=() NOPHASE=() ROW_LIVE=()
  local ROW_LIVE_READ=''
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1; shift ;;
      --all) all=1; shift ;;
      -?*) die "$usage" ;;
      *) tags+=("$1"); shift ;;
    esac
  done
  [ -n "$all" ] || [ "${#tags[@]}" -gt 0 ] || die "$usage"
  if [ -n "$all" ]; then
    board="$(notes board --json 2>/dev/null)" && [ -n "$board" ] || die "gate --all: notes board --json failed"
    mapfile -t -O "${#tags[@]}" tags < <(jq -r "$ROW_TAGS_JQ"'[.rows[]? | select(.state == "open" or .state == "doing") | row_tags[]] | unique | .[]' <<<"$board")
    # Each after/ tag an open row carries whose brief is no plan phase's, or whose text is a `check(` row (ar-8044): that tag never clears as stacked.
    local brief
    while IFS=$'\x1f' read -r t brief; do
      [ -n "$t" ] && { ! plan_phase_task "$brief" || is_check_row "$brief"; } && NOPHASE[$t]=1
    done < <(jq -r "$ROW_TAGS_JQ"'.rows[]? | select(.state == "open" or .state == "doing")
      | ([.text // "", (.details // [])[]] | join(" ") | gsub("[\n\u001f]"; " ")) as $b
      | row_tags[] | select(startswith("after/")) | "\(.)\u001f\($b)"' <<<"$board")
  fi
  local -A LIST_MEMO=()
  local LIST_MEMO_ON=1
  # Every after/ id in one `notes board --json --id` read: it finds a row wherever it sits (open in any
  # version, closed, dropped or dup-closed, either lane, rolled into a version note), which the open
  # board and its done feed do not (2026-11-23: a human row aimed at a later version and two dropped
  # agent rows all read "no board row has that id", and queue-starved tripped on them).
  for t in "${tags[@]}"; do t="${t#\#}"; if [[ "$t" == after/?* ]]; then ids+=("${t#after/}"); fi; done
  [ "${#ids[@]}" -eq 0 ] || rows_state "${ids[@]}" || unread=1
  for t in "${tags[@]}"; do
    t="${t#\#}" q="" why="" stack=""
    if [[ "$t" == after/?* ]]; then
      id="${t#after/}" r="${RS[$id]-}" via=""
      # A dup-closed row is the row it was folded into, through every hop rows_state read.
      for ((hop = 0; hop < AQ_GATE_DUP_HOPS; hop++)); do
        [[ "$r" == dup:?* ]] || break
        via+=" (folded into ${r#dup:})" id="${r#dup:}" r="${RS[${r#dup:}]-}"
      done
      case "$r" in
        dup:*) st=dead why="after ${t#after/}$via: folded more than $AQ_GATE_DUP_HOPS times; gate on the row that owns the work" ;;
        done) st=clear ;;
        dropped) st=dead why="after ${t#after/}$via: that row was dropped, so it never closes done; take the tag off the row" ;;
        open) st=pending why="after ${t#after/}$via (open)"
          # The row's item is live with an open PR: stacked, which clears the gate for a plan phase (it
          # builds on that PR; agent-land merges it once the item closed ok). `stack` names the item for
          # promote. With --all, only when every open row carrying the tag is a phase; one tag asked
          # alone, when the add asking stacks (stack_dependent). Any other row waits for the close (ar-4537).
          stack_row "$id"
          if [ -n "$STK" ]; then
            if { [ -n "$all" ] && [ -z "${NOPHASE[$t]-}" ]; } || { [ -z "$all" ] && stack_dependent; }; then
              st=clear why="stacked on $STK" stack="$STK_SLUG"
            else why="after ${t#after/}$via (open; its item's open PR $STK is a base only for a plan phase)"; fi
          fi ;;
        *) if [ -z "$unread" ]; then st=dead why="after ${t#after/}$via: no board row has that id$(after_fix "$id")"
           else st=pending why="after ${t#after/} (notes board --json failed)"; fi ;;
      esac
    elif gate_queue_tag "$t"; then
      q="$GQ"
      # A tag check_tags refuses (a bad time, an ask that can never release) is dead, as a board gate (AQ_BOARD_GATE); the rest hold_for answers.
      if why="$( (AQ_BOARD_GATE=1 check_tags "$q") 2>&1 >/dev/null)"; then
        hold_for "" "$q"
        why="${HOLD/:/ }"
        if [ -z "$HOLD" ]; then st=clear
        elif [ -n "$HOLD_DEAD" ]; then st=dead
        else st=pending
        fi
      else
        why="${why#agent-queue: }" st=dead
      fi
    else
      outbox_gate "$t" || { [ -z "$all" ] || continue; st=none; }
    fi
    case "$st" in pending | dead) rc=3 ;; esac
    [[ "$t" != hold/?* || "$st" != pending ]] || held+=("$t")
    gate_line "$t" "$st" "$why" "$q" "$stack" ""
  done
  [ -z "$all" ] || [ "${#held[@]}" -eq 0 ] || gate_grants "$board" "${held[@]}"
  return "$rc"
}

# outbox_writers <board json> -> the `#from/<writer>` of every line waiting in the outbox or a project's `## Inbox`
# (the board's `.inbox.lines`, the one count of what waits untriaged), lower-cased, one a line: the writer is the
# queue item a session's follow-up came from. The state of an #outbox/<slug> gate.
outbox_writers() {
  jq -r '.inbox.lines[]? | .raw // "" | [scan("(?i)(?:^|[[:space:]])#from/([A-Za-z0-9._-]+)")[]] | .[] | sub("[.-]+$"; "") | ascii_downcase' <<<"$1" | sort -u
}

# outbox_gate <tag> -> for an #outbox/<slug> gate, sets st and why (cmd_gate's locals, as is board, read here when not yet)
# and returns 0: pending while a follow-up from <slug> waits, dead once none does. Returns 1 for any other tag.
outbox_gate() {
  local slug="${1#outbox/}"
  [[ "$1" == outbox/?* ]] || return 1
  if [ -z "$board" ]; then board="$(notes board --json 2>/dev/null)" || board=""; fi
  if [ -z "$board" ]; then st=pending why="outbox $slug (notes board --json failed)"
  elif grep -qxF -- "${slug,,}" < <(outbox_writers "$board"); then st=pending why="outbox $slug (a follow-up from $slug waits in the outbox or an inbox for triage)"
  else st=dead why="outbox $slug: no line from $slug waits any more; triage filed it and rewrites this gate to #after/<its row> (agent-queue outbox-filed), or it was dropped with no row; take the tag off the row"; fi
}

# cmd_outbox_filed <slug> <board>:<id> [profile=<p>] -- triage filed the follow-up line `#from/<slug>` as row <id>: every
# open row gated #outbox/<slug> (a row its session returned on that line, `return --gate outbox/<slug>`) takes
# #after/<id> in its place (beside it while another line from <slug> still waits), so it starts once the prerequisite's row closes. A row never waits on its own id. Prints
# `<board>:<row> after/<id>` for each row it moved; exits 1 when one could not be moved (the gate reads dead until it is).
cmd_outbox_filed() {
  local usage="usage: agent-queue outbox-filed <slug> <board>:<id> [profile=<p>]"
  local slug="${1:?$usage}" ref="${2:?$usage}" prof="" a rc=0 p l i rp
  shift 2
  for a in "$@"; do case "$a" in profile=?*) prof="${a#profile=}" ;; *) die "$usage" ;; esac; done
  [[ "$ref" == ?*:?* && "$slug" =~ ^[A-Za-z0-9._-]+$ ]] || die "$usage"
  command -v notes >/dev/null || die "outbox-filed: no notes on PATH"
  local board; board="$(notes ${prof:+--profile "$prof"} board --json 2>/dev/null)" && [ -n "$board" ] || die "outbox-filed: notes board --json failed"
  # A line from <slug> that still waits keeps the gate: the row waits on it too, and on every row triage files from them.
  local last=1; ! grep -qxF -- "${slug,,}" < <(outbox_writers "$board") || last=""
  while IFS=$'\t' read -r p l i rp; do
    [ -n "$i" ] && [ "$i" != "${ref#*:}" ] || continue
    local fl=(); [ "$l" = agent ] && fl=(--agent)
    if notes ${rp:+--profile "$rp"} ptask "$p" "${fl[@]}" tag --add "after/${ref#*:}" ${last:+--remove "outbox/$slug"} "$i" >/dev/null 2>&1; then
      printf '%s:%s after/%s\n' "$p" "$i" "${ref#*:}"
    else
      echo "agent-queue: row $i on $p did not take #after/${ref#*:} for #outbox/$slug: notes ${rp:+--profile $rp }ptask $p ${fl[*]} tag --add after/${ref#*:} ${last:+--remove outbox/$slug }$i" >&2; rc=1
    fi
  done < <(jq -r --arg g "outbox/${slug,,}" "$ROW_TAGS_JQ"'.rows[]? | select((.state == "open" or .state == "doing") and .id != null)
    | select(row_tags | map(ascii_downcase) | index($g)) | "\(.project)\t\(.lane)\t\(.id)\t\(.profile // "")"' <<<"$board")
  return "$rc"
}

# gate_line <tag> <state> <why> <queue> <stack> <row> -- one line of cmd_gate's answer (its locals: json).
gate_line() {
  if [ -n "$json" ]; then
    jq -cn --arg tag "$1" --arg state "$2" --arg why "$3" --arg queue "$4" --arg stack "$5" --arg row "$6" \
      '{tag: $tag, state: $state, why: $why, queue: $queue, stack: $stack} + (if $row == "" then {} else {row: $row} end)'
  else
    printf '%-8s %s%s%s\n' "$2" "$1" "${6:+ (row $6)}" "${3:+: $3}"
  fi
}

# gate_grants <board json> <hold tag>... -- for each held #hold/<res> tag, a clear line naming the row
# for every open row carrying it that the hold grants by its row, epic or plan (grant_names): one
# agent-hold check --for a tag with every such row's names, its answer mapped back to the rows. The
# tag's own line stays pending, so every other row carrying it still waits; fleet-dispatch reads the
# row's line first (gate_wait). Why: a narrowing the human made was reason text no gate read, and the
# rows of a plan they approved sat behind #hold/critical (2026-11-24, ar-5235).
gate_grants() {
  local board="$1" t id rt text names all hit q n GQ
  shift
  # The names are split into one --for word each, never globbed (a plan path is free text).
  local -; set -f
  local -A NAMES=()
  for t in "$@"; do
    NAMES=() all=""
    while IFS=$'\x1f' read -r id rt text; do
      [ -n "$id" ] || continue
      names="$(grant_names "$id" "$text $rt")"
      NAMES[$id]="$names" all+=" $names"
    done < <(jq -r --arg t "$t" "$ROW_TAGS_JQ"'.rows[]? | select((.state == "open" or .state == "doing") and .id != null)
      | select(row_tags | index($t)) | [row_tags[] | select(startswith("of/")) | "#" + .] as $of
      | "\(.id)\u001f\($of | join(" "))\u001f\([.text // "", (.details // [])[]] | join(" ") | gsub("[\n\u001f]"; " "))"' <<<"$board")
    [ -n "$all" ] || continue
    # shellcheck disable=SC2086 # a word list: one --for name each
    hit="$("$AQ_HOLD" check "${t#hold/}" --no-caller --for $all 2>&1 >/dev/null | sed -n 's/^granted: [^ ]* for //p')"
    [ -n "$hit" ] || continue
    hit=" $hit "
    gate_queue_tag "$t"; q="$GQ"
    for id in "${!NAMES[@]}"; do
      for n in ${NAMES[$id]}; do
        [[ "$hit" == *" $n "* ]] || continue
        gate_line "$t" clear "granted $n by the ${t#hold/} hold" "$q" "" "$id"
        break
      done
    done
  done
}

# desk_class <tags> -> the item's desk:<class>, other when it names none.
desk_class() {
  local t
  for t in $1; do case "$t" in desk:?*) printf '%s' "${t#desk:}"; return ;; esac; done
  printf other
}

# human_away -- the human is away (fleet-presence); unread or a missing presence reads as here.
# Asked once per listing, so every item in it reads the same answer.
presence_word() { local p; p="$("$AQ_PRESENCE" 2>/dev/null)"; printf '%s' "${p%% *}"; }

human_away() { memo presence presence_word; [ "$MEMO_V" = away ]; }

# desk_starting <resource> -> the slug of an item started on that resource less than
# AQ_DESK_START_MIN ago, whose session may not have claimed it yet.
desk_starting() {
  local f st now
  now="$(date +%s)"
  while IFS= read -r f; do
    [ "$(fm_get "$f" desk_start)" = "$1" ] || continue
    st="$(date -d "$(fm_get "$f" started)" +%s 2>/dev/null)" || continue
    [ $((now - st)) -lt $((AQ_DESK_START_MIN * 60)) ] && { fm_get "$f" slug; return; }
  done < <(items_in "$AQ_DIR/running")
}

# desk_head <resource> -> "<file>\t<slug>\t<class>" of the queued item that takes the resource next:
# the best class (agent-hold classes), then priority, then the oldest. Only an item that could start
# counts: one still held by another tag (at:, after) would keep the desktop from the rest, and a
# desk:auth item counts only while the human is here.
desk_head() {
  local res="$1" f slug after tags pri cls rank p ranks away="" HOLD DESK_SCAN=1
  ranks="$("$AQ_HOLD" classes 2>/dev/null)"
  human_away && away=1
  # One awk reads every queued header (header_rows), not an fm_get per field per item: on 506
  # queued items that was 1,012 forks, 1.6 s of a 2.7 s listing (ar-2359).
  while IFS=$'\x1f' read -r f _ slug _ _ after tags _ _ _ _ pri; do
    [[ " $tags " == *" hold:$res "* ]] || continue
    cls="$(desk_class "$tags")"
    [ "$cls" = auth ] && [ -n "$away" ] && continue
    HOLD=""; hold_for "$after" "$tags" "" "$f"
    [ -z "$HOLD" ] || continue
    rank="$(awk -F'\t' -v c="$cls" '$1 == c { print $2 }' <<<"$ranks")"
    p=$(prio_rank "$pri") || p=1
    printf '%s\t%s\t%s\t%s\t%s\n' "${rank:-9}" "$p" "$f" "$slug" "$cls"
  done < <([ ! -d "$AQ_DIR/queued" ] || find "$AQ_DIR/queued" -maxdepth 1 -name '*.md' ! -name '.*' -printf '%T@\t%p\n' | header_rows) |
    sort -t$'\t' -k1,1n -k2,2n -k3,3 | awk -F'\t' -v OFS='\t' 'NR == 1 { print $3, $4, $5 }'
}

# desk_wait <resource> <tags> <file> -> sets HOLD while that free resource goes to another waiter
# first: one start per release, the best-ranked, where every waiter used to start and race for the
# claim. A desk:auth item waits while the human is away, since nobody can answer its prompt.
desk_wait() {
  local head
  [ -n "$3" ] || return 0
  if [ "$(desk_class "$2")" = auth ] && human_away; then
    HOLD="hold:$1 (desk:auth waits for the human, away)"; return
  fi
  memo "desk-start:$1" desk_starting "$1"
  [ -z "$MEMO_V" ] || { HOLD="hold:$1 (behind $MEMO_V, starting)"; return; }
  memo "desk:$1" desk_head "$1"; head="$MEMO_V"
  [ -n "$head" ] && [ "${head%%$'\t'*}" != "$3" ] || return 0
  head="${head#*$'\t'}"
  HOLD="hold:$1 (behind ${head%%$'\t'*}, ${head#*$'\t'})"
}

# hold_resource <name> -- an agent-hold resource name: one path segment of letters, digits, . _ -.
hold_resource() { [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]] && [ "$1" != . ] && [ "$1" != .. ]; }

# hold_pending <resource> [<names>] -> who holds that agent-hold resource and why, or nothing once it is
# free or grants one of <names> (grant_names: the work's row, epic and plan ids).
# Asked as no session (check --no-caller): the session the item will start does not exist yet,
# so the asker's own claim or grant is not one it would have. A resource a session needs (the
# mac-mini desktop, claimed by another) is waited on here instead of by a session polling or
# guessing an at: time: on 2026-11-06 a store-forms item needed mac-desktop while a session with
# no queue item held it, so there was nothing to put it after:. A failing agent-hold holds.
hold_pending() {
  local out rc
  # shellcheck disable=SC2086 # <names> is a word list: one --for name each
  out="$("$AQ_HOLD" check "$1" --no-caller ${2:+--for $2} 2>/dev/null)"; rc=$?
  [ "$rc" -ne 0 ] || return 0
  [ "$rc" -eq 1 ] && [ -n "$out" ] || { echo "agent-hold check failed, exit $rc"; return; }
  printf '%s\n' "${out#held: "$1" }"
}

# hold_tag <hold:resource tag> [<item file>] -> sets the caller's hold_why to why agent-hold holds that
# resource, empty when it is free; returns 1 when it holds but the item passes on a grant to its row,
# epic or plan (item_grant_names). A hold that grants no name passes none, so its items read no names
# and ask no check of their own: under a hold on 20 queued items those two forks each cost a listing a
# second (ar-7706). memo sets the caller's MEMO_V, as in hold_for.
hold_tag() {
  local gnames
  memo "$1" hold_pending "${1#hold:}"
  hold_why="$MEMO_V"
  [ -n "$hold_why" ] && [ -n "${2-}" ] || return 0
  memo "grants:${1#hold:}" hold_grants "${1#hold:}"
  [ -n "$MEMO_V" ] || return 0
  gnames="$(item_grant_names "$2")"
  memo "$1@$gnames" hold_pending "${1#hold:}" "$gnames"
  hold_why="$MEMO_V"
  [ -n "$hold_why" ]
}

# hold_grants <resource> -> the names that agent-hold resource's hold grants (agent-hold grants), or `?`
# when agent-hold cannot say, so hold_for asks the item's own check as it would for a grant.
hold_grants() { "$AQ_HOLD" grants "$1" 2>/dev/null || echo "?"; }

# rbw_pending <folder>/<name> <rbw_listing output> -> why that Bitwarden entry still holds an item, or
# nothing once rbw lists it (folder up to the first /). rbw_listing reads the list: read-only, so it never prompts and never reads a secret: only
# `rbw unlocked` and `rbw list --fields folder,name`, never get, unlock or sync (Auth-State Safety);
# rbw-agent's own sync brings a new entry in. Locked, missing or slow rbw (AQ_RBW_TIMEOUT_S, so a hung
# rbw-agent cannot stall a listing or a dispatch pass), a tools lease holder that does not answer, or no
# known holder holds, and the list says so. The item that deploys a key
# is filed with the ask to add it: keys added to rbw for trader on 2026-11-12 sat undeployed until asked.
rbw_pending() {
  case "$2" in listed | listed$'\n'*) ;; *) echo "$2"; return ;; esac
  grep -qxF -- "${1%%/*}"$'\t'"${1#*/}" <<<"${2#listed}" || echo "not in rbw yet"
}

# rbw_listing -> "listed" then rbw's folder/name list, or why it could not be read (rbw_pending). It reads
# where the vault is, the tools lease holder (fleet_tools_host): here when this machine holds that lease,
# else over the one ssh path to it (fleet_host_run), one call for both reads. The fleet lease holder that
# runs dispatch may have no rbw at all: razer-laptop read every rbw gate as locked, so none could clear (ar-7769).
rbw_listing() {
  local host out rc=0 at="" script
  # shellcheck disable=SC2016 # $1 (the rbw) and $2 (the timeout) are the script's own arguments, wherever it runs
  script='timeout "$2" "$1" unlocked </dev/null >/dev/null 2>&1 || exit 3
timeout "$2" "$1" list --fields folder,name </dev/null 2>/dev/null || exit 4'
  # shellcheck source=../lib/fleet-hosts.sh
  declare -F fleet_tools_host >/dev/null || . "${FLEET_HOSTS_LIB:-$AQ_BIN/../lib/fleet-hosts.sh}"
  host=$(fleet_tools_host) || { echo "rbw not read: no machine is known to hold the tools lease, where rbw is (fleet-lease status --lease tools)"; return; }
  if [ -z "$host" ]; then
    out=$(sh -c "$script" rbw-list "$AQ_RBW" "$AQ_RBW_TIMEOUT_S") || rc=$?
  else
    at=" on $host"
    # The holder's own rbw, from its PATH: AGENT_QUEUE_RBW names a binary on this machine.
    fleet_host "$host" >/dev/null || { echo "rbw not read: $host, the tools lease holder, is not in the fleet roster ($FLEET_HOSTS_GROUP)"; return; }
    out=$(fleet_host_run "$host" sh -c "$script" rbw-list rbw "$AQ_RBW_TIMEOUT_S" 2>/dev/null) || rc=$?
  fi
  case "$rc" in
    0) printf 'listed\n%s\n' "$out" ;;
    3) echo "rbw locked or missing$at" ;;
    4) echo "rbw list failed$at" ;;
    255) echo "rbw not read: $host, the tools lease holder, did not answer (ssh exit 255)" ;;
    *) echo "rbw not read$at (exit $rc)" ;;
  esac
}

# ask_pending <id>[=<option>[+<option>]] -> why that agent-ask still holds an item, or nothing once
# it is answered: with one of those options when named (the answer's first word, else the one
# option the answer names, agent-ask answer-names), or in free text, an answer that names no option,
# which reaches the work through the item's brief (fleet-dispatch ask_decisions). A phase gated on the
# human's decision (live money, a vendor) is queued behind its ask instead of held by an open
# session: on 2026-11-06 trader-real-money-plan sat 6h+ refusing to queue phases that would have
# started on their own. Pending, cancelled, no such ask, an empty answer, an answer naming another
# option or several, any other answer to an ask that lists no options, and free text to a want the ask does not
# offer all hold. 2026-11-12: three Shape City items failed on free-text answers to e76omL, xTxBqv and zIi8Xc.
# gate: aq-ask-pending
ask_pending() {
  local id="${1%%=*}" want="" f st ans names o
  [[ "$1" == *=* ]] && want="${1#*=}"
  [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || { echo "not an ask id"; return; }
  # No asks root at all (a host whose asks are not synced) says nothing about this ask: never "no such ask", which is dead.
  [ -d "$AQ_ASKS" ] || { echo "asks unreadable"; return; }
  f="$(compgen -G "$AQ_ASKS/*/$id.md" | awk 'NR==1')"
  [ -n "$f" ] || { echo "no such ask"; return; }
  st="$(sed -n '/^status: /{s///p;q;}' "$f")"
  [ "$st" = answered ] || { echo "${st:-unreadable}"; return; }
  # Any answer releases: the human's, the judge's or an agent's. Who may answer is agent-ask's call
  # (its agent_refused: an agent answers only what the judge would not send to the human), so the
  # gate does not ask again. 2026-11-23: routine retry and drop asks held 40+ rows on the human.
  [ -n "$want" ] || return 0
  ans="$(sed -n '/^answer: /{s///p;q;}' "$f")"; ans="${ans%% *}"; ans="${ans%[.,;:!]}"
  # A decision sheet's line or project gate (check_tags, AQ_BOARD_GATE) is no option, so no answer picks it, an answer
  # opening "project ..." or "line ..." included: answered, it reads dead and fleet-dispatch settle_sheet_line settles it.
  # Only on an ask whose options leave the word out, as a sheet's do: one that offers it, or offers none, matches as any want.
  case "${want,,}" in line | project)
    o="$(ask_options "$id" | awk '{ o = tolower($1); sub(/[.,;:!]$/, "", o); print o }')"
    [ -z "$o" ] || grep -qxF -- "${want,,}" <<<"$o" || { echo "answered ${ans:-nothing}, not $want"; return; } ;;
  esac
  case "+${want,,}+" in *"+${ans,,}+"*) return 0 ;; esac
  if [ -n "$ans" ] && [ -n "$(ask_options "$id")" ]; then
    # A failed read is no answer naming another option (ask_dead): it holds, and says so.
    names="$(AGENT_ASK_ROOT="$AQ_ASKS" "$AQ_ASK" answer-names "$id" 2>/dev/null)" || { echo "answered $ans, its option unreadable"; return; }
    # Free text releases only a want the ask offers. A want it does not offer (a decision sheet's line, which
    # fleet-dispatch settle_sheet_line reads line by line) holds for every answer, so it reads dead and is settled.
    if [ -z "$names" ]; then
      while IFS= read -r o; do
        o="${o%% *}"; case "+${want,,}+" in *"+${o%[.,;:!]}+"*) return 0 ;; esac
      done < <(ask_options "$id" | tr '[:upper:]' '[:lower:]')
    fi
    case "$names" in *$'\n'*) ;; *) case "+${want,,}+" in *"+${names,,}+"*) return 0 ;; esac ;; esac
  fi
  echo "answered ${ans:-nothing}, not $want"
}

# ask_dead <ask_pending's answer> -> 0 when that answer can never change: an ask goes pending -> answered | cancelled
# and stays there (agent-ask LIFECYCLE), so a cancelled ask, one answered with another option or with nothing, the
# judge's answer among them, and an id no ask has hold an item for good. hold_for reads it as dead, and settle-after
# --all settles it (settle_dead_ask). 2026-12-02: f984-once-harm-p3 and bnb-99 sat behind cancelled asks, read live.
ask_dead() { case "$1" in cancelled* | "no such ask" | "not an ask id" | "answered "*", not "*) return 0 ;; *) return 1 ;; esac; }

# dead_ask_tag <file> -> the item's first ask: tag whose ask can never release it (ask_dead), else nothing.
dead_ask_tag() {
  local t
  for t in $(fm_get "$1" tags); do
    [[ "$t" == ask:?* ]] && ask_dead "$(ask_pending "${t#ask:}")" && { printf '%s' "$t"; return 0; }
  done
  return 0
}

# ask_options <id> -> the ask's answer vocabulary, one option per line; nothing when it has none.
ask_options() {
  local f; f="$(compgen -G "$AQ_ASKS/*/${1%%=*}.md" | awk 'NR==1')"
  [ -n "$f" ] || return 0
  sed -n '/^options: */{s///p;q;}' "$f" | tr '|' '\n'
}

# nightly_pending <repo> <local stamp> [<day>] -> what that repo's night set (config/ci/nightly.json night
# and wide, never a cron) still waits for: the full runs created on <day> (the item's at: date), else each
# member's newest; nothing when they finished (a night with no run releases once its day is over: the
# nightly watch's red). A missing or stale state file, no night set, or schedules-sync failing, holds.
# The day is the at: date so a finished night stays released after midnight.
nightly_pending() {
  local out
  out="$(SCHEDULES_NOW="$(date -d "${2/T/ }" +%s)" "$AQ_SCHEDULES" pending "$1" ${3:+--day "$3"} 2>/dev/null)" && return 0
  printf '%s\n' "${out:-schedules state unreadable}"
}

# pr_state <owner/repo#N> -> the PR's state (MERGED, OPEN, CLOSED) from its forge (so_pr_view: a
# Forgejo-canonical repo, home-config, from Forgejo's API, else gh), or nothing when it cannot say,
# which holds the item. MERGED never changes, so it is cached for good; any other answer, a failed
# read included, for AQ_PR_TTL seconds, so a list or a dispatch pass costs one call per PR. Why: a
# Forgejo PR read through gh failed on every pass, uncached: 5,241 REST calls on 2026-11-14.
pr_state() {
  local ref="$1" f state
  f="$AQ_PR_CACHE/$(printf '%s' "$ref" | tr '/#' '__')"
  if [ -f "$f" ]; then
    state="$(cat "$f")"
    if [ "$state" = MERGED ] || [ $(( $(date +%s) - $(stat -c %Y "$f") )) -lt "$AQ_PR_TTL" ]; then
      echo "$state"; return
    fi
  fi
  state="$(so_pr_view "$ref" "$(so_pr_dir "$ref")" state .state)" || state=""
  mkdir -p "$AQ_PR_CACHE" && printf '%s\n' "$state" > "$f"
  echo "$state"
}

# gate_row <row> <profile> <lane> <tag>... -- add those gate tags to the board row through notes
# (`ptask tag --add`), as unstart_row writes it. Fails when notes does, with the command in GATE_HINT.
gate_row() {
  local row=$1 prof=$2 flag=() add=() t
  case "$3" in '' | agent) flag=(--agent) ;; esac
  shift 3
  for t in "$@"; do add+=(--add "$t"); done
  GATE_HINT="notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} tag ${add[*]} ${row#*:}"
  command -v notes >/dev/null &&
    notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" tag "${add[@]}" "${row#*:}" >/dev/null 2>&1
}

# return_gates <file> <chain> -> the board gate tags (no #, space-separated) for what a returned item still
# waits on, so its row waits on the board for the same: each live after: slug as after/<its row's id>,
# and each hold tag holding it now (gate_board_tag). An ask: tag goes back answered or not, so the
# human's answer still reaches the work when the row is promoted again (fleet-dispatch ask_decisions).
# An after: slug that closed ok is met, and one that closed otherwise is the dead cause the return
# settles, so neither goes, but the failed item a settle-after return keeps (AQ_KEEP_AFTER) goes as
# after/<its row's id>, since that row runs again. Nor does an after: item with no row that is in <chain> (the slugs this
# return closes, space-padded): it closes here undelivered, so nothing is left to wait on. Dies naming
# a hold with no board form: any other after: item with no row, or a tag value a hashtag cannot carry.
return_gates() { pending_gates "$(fm_get "$1" slug)" "$(fm_get "$1" after)" "$(fm_get "$1" tags)" "$2" return; }

# pending_gates <slug> <after> <tags> <chain> <verb> -> return_gates for these header values; <verb> is
# the act a die names (`return`, or `hold` for an add, cmd_add). An add passes no chain.
pending_gates() {
  local slug=$1 chain=$4 verb=$5 s g row t attag="" desk="" out="" AST HOLD HOLD_DEAD GB
  for s in $2; do
    after_status "$s"
    # A closed after: is met or settled, except the failed item settle-after keeps (AQ_KEEP_AFTER): its row runs again.
    if [ -z "$AST" ]; then g="$(find_item "$s")"
    elif [[ " ${AQ_KEEP_AFTER-} " == *" $s "* ]]; then g="$(latest_done "$s")"
    else continue; fi
    row=""
    [ -z "$g" ] || row="$(item_row "$g")"
    [ -n "$row" ] || [[ "$chain" != *" $s "* ]] || continue
    if [ -z "$row" ]; then
      [ "$verb" = return ] || die "cannot hold $slug on the board: it waits on $s, which has no board row for its row to wait on (#after/<row-id>); give $s a row (agent-queue set $s row=<board>:<id>), or add $slug without --after $s"
      die "cannot return $slug: it waits on $s, which has no board row for its row to wait on (#after/<row-id>); return $s, which takes $slug back with it, or set $slug after= without it"
    fi
    [[ "${row#*:}" =~ ^[A-Za-z0-9_./-]+$ ]] ||
      die "cannot $verb $slug: it waits on $s, whose row id '${row#*:}' has no board form (a hashtag is letters, digits and _ . / -)"
    out+=" after/${row#*:}"
  done
  for t in $3; do [[ "$t" =~ ^at:[0-9]{4}-[0-9]{2}-[0-9]{2}T ]] && attag="$t"; done
  for t in $3; do
    # A return strips a gate on the item's own PR: its row would wait on the merge of the work it is
    # about to restart, and never start (ar-4042).
    if [[ "$t" == pr:?* ]] && own_pr "$slug" "${t#pr:}"; then
      echo "agent-queue: $slug: dropped $t from the gates, it is the item's own PR" >&2
      continue
    fi
    case "$t" in
      # A gate on an ask that does not exist waits on nothing anyone can answer, and the board could never settle it.
      ask:?*) [ "$(ask_pending "${t#ask:}")" != "no such ask" ] || { echo "agent-queue: $slug: dropped $t from the gates, no agent-ask has that id" >&2; continue; } ;;
      # Not a gate: the rank its hold: gives it among the desk's waiters (desk_wait), which promote puts back.
      desk:?*) desk="desk/${t#desk:}"; continue ;;
      # Judged with the item's at: date, as hold_for judges a nightly: on that night.
      at:* | rbw:* | pr:* | hold:* | nightly:*) hold_for "" "$t${attag:+ $attag}"; [[ "$HOLD" == "$t"* ]] || continue ;;
      *) continue ;;
    esac
    gate_board_tag "$t" ${attag:+"${attag:3:10}"} ||
      die "cannot $verb $slug: its hold $t has no board form (a hashtag is letters, digits and _ . / -); ${chain:+set $slug tags= without it first}${chain:-pass --tags without it}"
    out+=" $GB"
  done
  [[ -z "$desk" || " $out" != *" hold/"* ]] || out+=" $desk"
  printf '%s' "${out# }"
}

# add_gates <slug> <after> <tags> -> sets AFTER_ITEMS to the item slugs of <after>, AFTER_ROWS to each
# <after> word that is an open row's id and no item's slug and whose gate is still pending, and ADD_HOLD to
# what the item's own after: and tags hold it on now (hold_for), empty when it can start. An add the queue
# takes waits on ADD_HOLD in queued/ (add_hold); a wait on a board row has no form on an item, so that add
# is filed as its row gated #after/<id> (add_board_hold, board_gates). Dies on a hold that never releases.
add_gates() {
  local s st rows="" HOLD HOLD_DEAD HOLD_STACK
  AFTER_ITEMS=""
  for s in $2; do
    if [[ "$s" =~ ^[a-z0-9]+-[0-9]+$ ]] && [ -z "$(find_item "$s")" ] && [ -z "$(done_status "$s")" ]; then
      # A row add --plan just filed is open: no board read to say so.
      [[ " ${AQ_ROWS_FILED-} " != *" $s "* ]] || { rows+=" $s"; continue; }
      st="$( (cmd_gate "after/$s") 2>&1)" && continue
      case "$st" in pending*) rows+=" $s" ;; *) die "--after $s: ${st#* after/$s: }" ;; esac
    else AFTER_ITEMS+="${AFTER_ITEMS:+ }$s"; fi
  done
  check_after "$AFTER_ITEMS" "$1"
  hold_for "$AFTER_ITEMS" "$3"
  [ -z "$HOLD_DEAD" ] || die "$1 would never start: $HOLD"
  AFTER_ROWS="${rows# }" ADD_HOLD="$HOLD"
}

# board_gates <slug> <tags> -> sets GATES to the board gate tags (no #, space-separated) of an add filed as
# its board row (add_board_hold): pending_gates for ADD_HOLD, plus after/<id> for each AFTER_ROWS.
board_gates() {
  local s
  GATES=""
  [ -z "$ADD_HOLD" ] || GATES="$(pending_gates "$1" "$AFTER_ITEMS" "$2" "" hold)" || exit 1
  for s in $AFTER_ROWS; do GATES+="${GATES:+ }after/$s"; done
}

# check_after <slugs> [<own slug>] -- die on an `after:` slug no item has, or one naming the item
# itself, since neither ever releases: add, add --plan and `set after=` check.
# gate: aq-check-after
check_after() {
  local s
  for s in $1; do
    [ "$s" != "${2-}" ] || die "--after $s: an item cannot wait on itself"
    [ -n "$(find_item "$s")" ] || [ -n "$(done_status "$s")" ] || die "--after $s: no item has that slug"
  done
}

# own_pr <slug> <owner/repo#N> -- succeeds when that PR is one the item <slug> itself recorded (its pr:
# or open_pr:, or one the same `set` writes: OWN_PR_SET; the forge names are case-blind). A pr: gate on it waits for the item's own work to merge,
# so it never releases (ar-4042).
own_pr() {
  local f ref refs="${OWN_PR_SET-}"
  f="$(find_item "$1")" && [ -n "$f" ] && refs+=" $(fm_get "$f" open_pr) $(fm_get "$f" pr)"
  for ref in ${refs//,/ }; do
    [ "${ref,,}" != "${2,,}" ] || return 0
  done
  return 1
}

# check_tags <tags> [<slug>] -- die on a hold tag the queue could not read, so a gate is never silently
# open or shut: add and `set tags=` both check. Given the item's <slug> (set), a pr: tag on the item's
# own PR is refused too: the item would wait on its own merge.
# gate: aq-check-tags
check_tags() {
  local tag why opts rest opt GQ
  for tag in $1; do
    case "$tag" in
      at:*) [[ "$tag" =~ ^at:([0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T)?([01][0-9]|2[0-3]):[0-5][0-9]$ ]] ||
        die "a time tag is at:HH:MM or at:YYYY-MM-DDTHH:MM, not $tag" ;;
      pr:*) [[ "$tag" =~ ^pr:[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$ ]] || die "a PR tag is pr:<owner>/<repo>#<N>, not $tag"
        [ -z "${2-}" ] || ! own_pr "$2" "${tag#pr:}" ||
          die "$tag is the PR $2 opened itself: a gate on it waits for the item's own merge and never releases; set tags= without it" ;;
      nightly:*) [[ "$tag" =~ ^nightly:[A-Za-z0-9_.-]+$ ]] || die "a nightly tag is nightly:<repo>, the repo's name, not $tag" ;;
      ask:*) [[ "$tag" =~ ^ask:[A-Za-z0-9_-]+(=[^[:space:]]+)?$ ]] || die "an ask tag is ask:<id>[=<option>[+<option>]], not $tag"
        # An ask already cancelled, or answered with another option, can never release
        # the item: on 2026-11-07 can-we-get-cloud-vast-clarke-p3-live was queued behind an ask the
        # judge had answered at post, and upwork-p2..p5 behind one cancelled later.
        why="$(ask_pending "${tag#ask:}")"
        case "$why" in
          "" | pending) ;;
          "no such ask") die "$tag: no agent-ask has that id; post the ask first" ;;
          "asks unreadable" | *"option unreadable") die "$tag: its ask could not be read here ($why); try again once the asks are readable" ;;
          *) die "$tag: that ask can never release it ($why); post a new one with agent-ask post" ;;
        esac
        # With no option named, every answer releases the item, a "stop" among them.
        # A name the ask does not offer can never match an answer, so the item would wait for good.
        # An answer matches on its first word (ask_pending), and a slug may itself contain a +.
        # A board gate (AQ_BOARD_GATE, gate) names one on purpose: a decision sheet's #ask/<sheet>/line or
        # /project (fleet-dispatch sheet_open) is the human's while the sheet is pending and reads dead once
        # answered (ask_pending), when settle_sheet_line settles it. Read here as dead, every row on a pending
        # sheet was unowned (plan mighty-dawn P14). Any other word on a board gate is still a typo.
        case "${AQ_BOARD_GATE:-}:${tag##*=}" in 1:line|1:project) continue ;; esac
        opts="$(ask_options "${tag#ask:}")"
        [ -n "$opts" ] || continue
        if [[ "$tag" != *=* ]]; then
          die "$tag: that ask offers ${opts//$'\n'/,}; name the answers that release the item: $tag=<option>[+<option>]"
        fi
        rest="+${tag#*=}+"; rest="${rest,,}"
        while IFS= read -r opt; do
          opt="${opt%% *}"; opt="${opt%[.,;:!]}"
          rest="${rest//"+${opt,,}+"/+}"
        done <<<"$opts"
        [ "$rest" = + ] || die "$tag: that ask offers ${opts//$'\n'/,}, and those are what an answer can match" ;;
      hold:*) hold_resource "${tag#hold:}" || die "a hold tag is hold:<resource>, an agent-hold name (letters, digits, . _ -), not $tag" ;;
      desk:*) "$AQ_HOLD" classes | cut -f1 | grep -qx -- "${tag#desk:}" ||
        die "a desk tag is desk:<class>, one of: $("$AQ_HOLD" classes | cut -f1 | paste -sd' '), not $tag" ;;
      needs:*) [ "$tag" = needs:cluster ] || die "a needs tag is needs:cluster (an item that needs the cluster login stays on the workstation), not $tag" ;;
      rbw:*) [[ "$tag" =~ ^rbw:[^/[:space:]]*/[^[:space:]]+$ ]] || die "an rbw tag is rbw:<folder>/<name>: a top-level folder (empty for an entry in no folder: rbw:/<name>), then the entry name after the first /, no spaces in either, not $tag" ;;
      # A board gate (#at/..., #rbw/...) is the row's form, and nothing reads it on an item.
      at/* | rbw/* | ask/* | pr/* | hold/* | nightly/* | after/*)
        gate_queue_tag "$tag" && die "$tag is a board row's gate, and an item's hold is read in the queue form: use ${GQ// /,}" ||
          die "$tag is a board row's gate form, which an item does not read" ;;
    esac
  done
}

# waits_on <file> <slug> -- the item's `after:` names that slug.
waits_on() {
  local s
  local -a a
  read -ra a <<<"$(fm_get "$1" after)"
  for s in "${a[@]}"; do [ "$s" != "$2" ] || return 0; done
  return 1
}

# waits_turn <slug> <priority> -- exit 0, and say so, when agent-queue must not start the item itself:
# a normal or low one waits for a dispatch pass, which starts the queue in priority order, so such work
# never jumps it (the human, 2026-11-12; normal "waits its turn", priority.md). Urgent and high start at
# once. The one place this rule lives.
waits_turn() {
  [ "$2" = normal ] || [ "$2" = low ] || return 1
  echo "agent-queue: $1 is $2 priority, so a dispatch pass starts it in its turn"
}

# dispatch_held <slugs> -- exit 0, and say so, when the dispatch hold (hold_pending, asked as no session)
# keeps agent-queue from starting those items itself, at add or when the item they wait on closes; a
# failing agent-hold holds. The one place both starts check it. 2026-11-12: an urgent plan item
# started at add under the human's dispatch hold.
dispatch_held() {
  local why; why="$(hold_pending dispatch)"
  [ -n "$why" ] || return 1
  echo "agent-queue: dispatch is held ($why), so $1 stays queued for the next dispatch pass" >&2
}
