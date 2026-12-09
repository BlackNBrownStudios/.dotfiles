# shellcheck shell=bash
# agent-queue lib/gates.sh: Whether a queued item may start (hold_for, the Rust evaluator src/queue/hold.rs, and the bash glue it runs: the forge read, the checkout a PR maps to, rbw), the tag checks, and the gate verb with its gate lines and grants.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# start_gate <slug> <after> <tags> <verb> <fix> [<item file>] -- a start by hand (add --running, move
# running of a queued item) waits on what holds the item, as the queue does: a live or dead after: or a
# tag gate that is not clear refuses it, naming <fix> (ar-3260). <item file>: the queued item, for
# the stack check; none for an add.
# gate: aq-hold-for
start_gate() {
  local HOLD HOLD_DEAD
  hold_for "$2" "$3" "" "${6-}"
  [ -z "$HOLD_DEAD" ] || die "$1 cannot $4: $HOLD"
  [ -z "$HOLD" ] || die "$1 waits on $HOLD, so it cannot $4: $5"
}

# hold_reason <file> -> why a queued item cannot start yet, or nothing when it can.
hold_reason() {
  local HOLD=""
  hold_for "$(fm_get "$1" after)" "$(fm_get "$1" tags)" "$1"
  [ -z "$HOLD" ] || printf '%s\n' "$HOLD"
}

# after_status <slug> -> sets AST to what an `after:` waits on: empty while the slug has a live item
# (queued, running or waiting), else its latest done status. A re-queued slug is work again, whatever
# done/ holds. hold_for reads the same in Rust (src/queue/hold.rs after_status).
after_status() {
  AST=""
  [ -n "$(find_item "$1")" ] || AST="$(done_status "$1")"
}

# stack_same_checkout <PR ref> <project> -- rc 1 when the PR lives in a repo whose checkout is not the
# project's own: the dependent's worktree is cut in its project's checkout, which holds no commit of
# that PR, so dispatch's start failed on it every pass and the kick runner read red (ar-5124: hc-956
# after hc-955's PR in .dotfiles). The project is the item's, or the add under way's (AQ_ADD_PROJECT); a
# board-row gate (cmd_gate after/<row>) knows none, and the item it promotes is held by this check.
# Unresolved on either side counts as the same: the old behaviour.
# Glue: hold_for runs it (`glue same-checkout`) for every stack it found (src/queue/hold.rs after_stack).
stack_same_checkout() {
  local repo proj pdir odir
  [[ "$1" =~ ^[^/]+/([^/#]+)#[0-9]+$ ]] && [ -n "${2-}" ] || return 0
  repo="${BASH_REMATCH[1]}"
  proj="$(project_of_repos_json "$repo" | jq -r '.[]' 2>/dev/null)" && [ -n "$proj" ] || return 0
  pdir="$(project_repo_path "$proj")"; odir="$(project_repo_path "$2")"
  [ -z "$pdir" ] || [ -z "$odir" ] || [ "$pdir" = "$odir" ]
}

# add_stacks <text> <tags> <type> -- prints 1 when the add under way may stack on its after: item's open PR
# (hold_for's stack check for an add, AQ_ADD_STACKS): a --plan phase (AQ_ITEM_PLAN) or phase brief whose
# row type is no check. A validate item never does: it stacks only on the PR it reviews (hold.rs review_stack).
add_stacks() {
  if [ "$3" != check ] && { [ -n "${AQ_ITEM_PLAN:-}" ] || plan_phase_task "$1"; }; then echo 1; fi
}

# hold_store <op> <arg>... -- a hold op of the store core (src/queue/hold.rs: hold-for, pr-state,
# hold-pending, stack-pr) with the world it reads: the programs and settings the entry names (AQ_HOLD,
# AQ_PRESENCE, AQ_SCHEDULES, the PR cache, the desk's start window, the priority words, AGENT_QUEUE_NOW)
# and the add under way (AQ_ADD_STACKS, AQ_ADD_PROJECT). Its glue is this entry (cmd_glue). Fd 8 is
# closed: a probe it runs must not keep the queue lock held. No hold op answers no, so exit 1 is fatal too:
# a failed evaluation must never read as no hold.
hold_store() {
  local op="$1"; shift
  aq_store "$op" "$@" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" --hold-bin "$AQ_HOLD" --presence "$AQ_PRESENCE" \
    --schedules "$AQ_SCHEDULES" --pr-cache "$AQ_PR_CACHE" --pr-ttl "$AQ_PR_TTL" --desk-start-min "$AQ_DESK_START_MIN" \
    --prio-words "${PRIO_WORDS[*]}" --glue "$SPLIT_DIR/agent-queue" --add-project "${AQ_ADD_PROJECT-}" \
    ${AGENT_QUEUE_NOW:+--now "$AGENT_QUEUE_NOW"} ${AQ_ADD_STACKS:+--add-stacks} 8>&- || { local rc=$?; store_rc "$((rc == 1 ? 2 : rc))"; }
}

# hold_for <after> <tags> [<file>] [<item file>] -> sets HOLD to why the item with these header values
# cannot start yet (empty: it can), HOLD_DEAD to 1 when that hold can never release (cmd_gate reads it),
# and HOLD_STACK to "<slug>=<PR>" for an after: slug that is live with an open PR, when the item waiting is
# a plan phase that is no check or a validate item (stacked: no hold). <file> is that item, which also
# names the human's work in a dead hold; <item file> names it for the stack check alone. The rules, each
# with its why, are src/queue/hold.rs (Eval::hold); a listing asks every queued item's in one call (holds_load).
# gate: aq-hold-for
hold_for() {
  local out
  out="$(printf '%s\x1f%s\x1f%s\x1f%s\n' "$1" "$2" "${3-}" "${4-}" | hold_store hold-for)"
  IFS=$'\x1f' read -r -d $'\x1e' HOLD HOLD_DEAD HOLD_STACK <<<"$out"
}

# holds_load <key>... -- one hold-for record a key on stdin (<after>\x1f<tags>\x1f<file>\x1f<item file>), and
# sets HB_WHY[<key>], HB_DEAD[<key>] and HB_STACK[<key>] (hold_for's HOLD, HOLD_DEAD and HOLD_STACK) from
# one hold-for call, which the caller declares. A listing or a gate --all asks every hold in one evaluation, so
# a probe (presence, the rbw listing, a PR's state, an agent-hold check) runs once, never a fork per item (ar-7868).
holds_load() {
  local out why dead stk i=1
  out="$(hold_store hold-for)" || return
  while IFS=$'\x1f' read -r -d $'\x1e' why dead stk; do
    HB_WHY[${!i}]="$why" HB_DEAD[${!i}]="$dead" HB_STACK[${!i}]="$stk"
    i=$((i + 1))
  done <<<"$out"
}

# cmd_glue <probe> <arg>... -- the shared bash the hold evaluator runs as a program, until the forge client
# is ported (plan P43): `pr-state <ref>`, `same-checkout <ref> <project>` (stack_same_checkout's exit) and
# `rbw-listing`. pr-state prints OPEN and the list file on a second line when the PR is in its repo's open
# list (pr_listed_open; hold.rs dates its cache entry by that file, as old as the list), else the state
# so_pr_view reads (a Forgejo-canonical repo from Forgejo's API, else gh), empty when it cannot say.
cmd_glue() {
  # gate: none
  local dir list
  case "${1-}" in
    pr-state) [ $# -eq 2 ] || die "usage: agent-queue glue pr-state <ref>"
      dir="$(so_pr_dir "$2")"
      if list="$(pr_listed_open "$2" "$dir")"; then printf 'OPEN\n%s\n' "$list"
      else so_pr_view "$2" "$dir" state .state; fi ;;
    same-checkout) [ $# -eq 3 ] && stack_same_checkout "$2" "$3" ;;
    rbw-listing) [ $# -eq 1 ] && rbw_listing ;;
    *) die "usage: agent-queue glue pr-state <ref> | same-checkout <ref> <project> | rbw-listing" ;;
  esac
}

# gate_queue_tag <board tag> -> sets GQ to the queue tags that gate means (space-separated); returns 1
# when it is no gate. after/ and outbox/ have none: cmd_gate reads the board for them. An ask/<id> naming no option,
# on an ask that offers some, names them all (check_tags wants them named): any answer releases it.
# The mapping is the fleet crate's (src/queue/tags.rs queue_tag). A new kind also goes in notes-cli's
# GATE_KINDS (project_tasks/filing.rs), or `ptask edit --text` drops it.
gate_queue_tag() {
  local rc=0
  GQ="$(aq_store gate-queue-tag "$1" --asks "$AQ_ASKS")" || rc=$?
  [ "$rc" -eq 0 ] && return 0
  GQ=""
  store_rc "$rc"
}

# gate_board_tag <queue tag> [<day>] -> sets GB to that hold's board gate tag (no #), a nightly: one
# dated <day> (the item's at: date) when given; returns 1 when it has none: no hold tag, or a value a
# hashtag cannot carry (src/queue/tags.rs board_tag).
gate_board_tag() {
  local rc=0
  GB="$(aq_store gate-board-tag "$1" ${2:+--day "$2"})" || rc=$?
  [ "$rc" -eq 0 ] && return 0
  GB=""
  store_rc "$rc"
}

# stack_row <row id> -> sets STK to the open PR of the live item working that row (src/queue/hold.rs stack_pr) and
# STK_SLUG to its slug; both empty when no live item of that row has one. The caller (cmd_gate)
# declares ROW_LIVE and ROW_LIVE_READ; the live items' rows are read once into it (row_live_load).
stack_row() {
  local s
  STK="" STK_SLUG=""
  row_live_load
  for s in ${ROW_LIVE[$1]-}; do
    STK_SLUG="$s"
    STK="$(hold_store stack-pr "$STK_SLUG")"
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

# gate_nophase <board json> -> each after/ tag an open row carries whose brief is no plan phase's, or whose
# type is check (it measures what is live, ar-8044), one a line: cmd_gate never clears it as stacked.
gate_nophase() {
  local t brief rtype
  while IFS=$'\x1f' read -r t rtype brief; do
    [ -z "$t" ] || { [ "$rtype" != check ] && plan_phase_task "$brief"; } || printf '%s\n' "$t"
  done < <(jq -r "$ROW_TAGS_JQ"'.rows[]? | select(.state == "open" or .state == "doing")
    | ([.text // "", (.details // [])[]] | join(" ") | gsub("[\n\u001f]"; " ")) as $b
    | (.type // "") as $ty | row_tags[] | select(startswith("after/")) | "\(.)\u001f\($ty)\u001f\($b)"' <<<"$1")
}

# gate_holds <tag>... -- for each board tag with queue hold tags, GQS[<tag>] its queue tags (gate_queue_tag)
# and either BAD[<tag>], why check_tags refuses them (a bad time, an ask that can never release: dead, as a
# board gate, AQ_BOARD_GATE), or its hold in HB_WHY, HB_DEAD and HB_STACK. Every hold is one hold-for call
# (holds_load): one evaluation reads presence, the rbw listing and each PR's state once for every tag.
# The caller (cmd_gate) declares the arrays.
gate_holds() {
  local t why GQ
  local -a keys=()
  for t in "$@"; do
    t="${t#\#}"
    [[ "$t" != after/?* ]] && [ -z "${GQS[$t]+x}" ] && gate_queue_tag "$t" || continue
    GQS[$t]="$GQ"
    if why="$( (AQ_BOARD_GATE=1 check_tags "$GQ") 2>&1 >/dev/null)"; then keys+=("$t"); else BAD[$t]="${why#agent-queue: }"; fi
  done
  [ "${#keys[@]}" -eq 0 ] || holds_load "${keys[@]}" < <(for t in "${keys[@]}"; do printf '\x1f%s\x1f\x1f\n' "${GQS[$t]}"; done)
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
  local json="" all="" board="" unread="" t q st why id r via hop rc=0 GQ stack STK STK_SLUG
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
    while IFS= read -r t; do NOPHASE[$t]=1; done < <(gate_nophase "$board")
  fi
  local -A GQS=() BAD=() HB_WHY=() HB_DEAD=() HB_STACK=()
  gate_holds "${tags[@]}"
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
          # alone, when the add asking stacks (AQ_ADD_STACKS). Any other row waits for the close (ar-4537).
          stack_row "$id"
          if [ -n "$STK" ]; then
            if { [ -n "$all" ] && [ -z "${NOPHASE[$t]-}" ]; } || { [ -z "$all" ] && [ -n "${AQ_ADD_STACKS-}" ]; }; then
              st=clear why="stacked on $STK" stack="$STK_SLUG"
            else why="after ${t#after/}$via (open; its item's open PR $STK is a base only for a plan phase that builds, not a check)"; fi
          fi ;;
        *) if [ -z "$unread" ]; then st=dead why="after ${t#after/}$via: no board row has that id$(after_fix "$id")"
           else st=pending why="after ${t#after/} (notes board --json failed)"; fi ;;
      esac
    elif [ -n "${GQS[$t]+x}" ]; then
      q="${GQS[$t]}"
      if [ -n "${BAD[$t]+x}" ]; then why="${BAD[$t]}" st=dead
      else
        why="${HB_WHY[$t]/:/ }"
        if [ -z "${HB_WHY[$t]}" ]; then st=clear
        elif [ -n "${HB_DEAD[$t]}" ]; then st=dead
        else st=pending
        fi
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
# for every open row carrying it that the hold grants by its row, epic or plan (src/queue/hold.rs grant_names): one
# agent-hold check --for a tag with every such row's names, its answer mapped back to the rows. The
# tag's own line stays pending, so every other row carrying it still waits; fleet-dispatch reads the
# row's line first (gate_wait). Why: a narrowing the human made was reason text no gate read, and the
# rows of a plan they approved sat behind #hold/critical (2026-11-24, ar-5235).
gate_grants() {
  local board="$1" t id names all hit q n GQ
  shift
  # The names are split into one --for word each, never globbed (a plan path is free text).
  local -; set -f
  local -A NAMES=()
  for t in "$@"; do
    NAMES=() all=""
    while IFS=$'\x1f' read -r id names; do
      [ -n "$id" ] || continue
      NAMES[$id]="$names" all+=" $names"
    done < <(jq -r --arg t "$t" "$ROW_TAGS_JQ"'.rows[]? | select((.state == "open" or .state == "doing") and .id != null)
      | select(row_tags | index($t)) | [row_tags[] | select(startswith("of/")) | "#" + .] as $of
      | "\(.id)\u001f\([.text // "", (.details // [])[]] | join(" ") | gsub("[\n\u001f]"; " ")) \($of | join(" "))"' <<<"$board" \
      | { aq_store grant-names 8>&- || store_rc $?; })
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

# hold_resource <name> -- an agent-hold resource name: one path segment of letters, digits, . _ -.
hold_resource() { [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]] && [ "$1" != . ] && [ "$1" != .. ]; }

# hold_pending <resource> -> who holds that agent-hold resource and why, or nothing once it is free,
# asked as no session (src/queue/hold.rs hold_pending).
hold_pending() { hold_store hold-pending "$1"; }

# rbw_listing -> "listed" then rbw's folder/name list, or why it could not be read (src/queue/hold.rs rbw_pending). Read-only: only
# `rbw unlocked` and `rbw list --fields folder,name`, never get, unlock or sync (Auth-State Safety). Glue: hold_for runs it. It reads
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
# which reaches the work through the item's brief (fleet-dispatch ask_decisions). Pending, cancelled, no such ask,
# an empty answer, an answer naming another option or several, any other answer to an ask that lists no options,
# and free text to a want the ask does not offer all hold. The rule and its history: src/queue/asks.rs pending.
# gate: aq-ask-pending
ask_pending() { aq_store ask-pending "$1" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" || store_rc $?; }

# ask_dead <ask_pending's answer> -> 0 when that answer can never change (src/queue/asks.rs dead). hold_for reads
# it as dead, and settle-after --all settles it (settle_dead_ask).
ask_dead() { aq_store ask-dead "$1" || store_rc $?; }

# dead_ask_tag <file> -> the item's first ask: tag whose ask can never release it (ask_dead), else nothing.
dead_ask_tag() {
  local t
  for t in $(fm_get "$1" tags); do
    [[ "$t" == ask:?* ]] && ask_dead "$(ask_pending "${t#ask:}")" && { printf '%s' "$t"; return 0; }
  done
  return 0
}

# ask_options <id> -> the ask's answer vocabulary, one option per line; nothing when it has none.
ask_options() { aq_store ask-options "$1" --asks "$AQ_ASKS" || store_rc $?; }

# pr_state <owner/repo#N> -> the PR's state (MERGED, OPEN, CLOSED), or nothing when its forge cannot say,
# cached as src/queue/hold.rs pr_state says (MERGED for good, any other answer AQ_PR_TTL seconds).
pr_state() { hold_store pr-state "$1"; }

# pr_listed_open <owner/repo#N> <checkout> -> the list file, when the PR is in its repo's open-PR list,
# which gh reads once per repo per AQ_PR_TTL into $AQ_PR_CACHE/_open_<owner>_<repo>. Only a ref so_ref_forgejo reads on gh
# (rc 1) is listed; a Forgejo one is read alone as before. A failed read caches "unread", which names no
# PR, so every PR falls to its own read and nothing is answered wrong. Why: one `pr view` per held PR
# per TTL was 723 calls/h on the App (2026-12-08), which ran its 5,000 out and spilled onto the
# human's token.
pr_listed_open() {
  local ref="$1" repo l tmp rc=0
  [[ "$ref" =~ ^[^/]+/[^/#]+#[0-9]+$ ]] || return 1
  so_ref_forgejo "$ref" "$2" >/dev/null 2>&1 || rc=$?
  [ "$rc" -eq 1 ] || return 1
  repo="${ref%#*}"
  l="$AQ_PR_CACHE/_open_${repo//\//_}"
  if [ ! -f "$l" ] || [ $(( $(date +%s) - $(stat -c %Y "$l") )) -ge "$AQ_PR_TTL" ]; then
    mkdir -p "$AQ_PR_CACHE" && tmp="$(mktemp "$l.XXXXXX")" || return 1
    gh pr list -R "$repo" --state open --limit 1000 --json number -q '.[].number' > "$tmp" 2>/dev/null \
      || echo unread > "$tmp"
    mv -f "$tmp" "$l"
  fi
  grep -qx "${ref##*#}" "$l" && printf '%s\n' "$l"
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

# own_prs <slug> -> the PRs the item <slug> itself recorded (its pr: or open_pr:, and any the same `set`
# writes: OWN_PR_SET), space-separated. A pr: gate on one waits for the item's own work to merge, so it never
# releases (ar-4042).
own_prs() {
  local f refs="${OWN_PR_SET-}"
  f="$(find_item "$1")" && [ -n "$f" ] && refs+=" $(fm_get "$f" open_pr) $(fm_get "$f" pr)"
  printf '%s' "$refs"
}

# own_pr <slug> <owner/repo#N> -- succeeds when that PR is one the item <slug> itself recorded (the forge
# names are case-blind).
own_pr() {
  local ref
  for ref in $(own_prs "$1"); do
    [ "${ref,,}" != "${2,,}" ] || return 0
  done
  return 1
}

# check_tags <tags> [<slug>] -- die on a hold tag the queue could not read, so a gate is never silently
# open or shut: add and `set tags=` both check. Given the item's <slug> (set), a pr: tag on the item's
# own PR is refused too: the item would wait on its own merge. The rules are src/queue/tags.rs check; a
# board gate (AQ_BOARD_GATE, gate) may name a decision sheet's line or project.
# gate: aq-check-tags
check_tags() {
  local -a args=()
  [[ "$1" == *[![:space:]]* ]] || return 0
  [ -z "${AQ_BOARD_GATE:-}" ] || args+=(--board-gate)
  [ -z "${2-}" ] || args+=(--slug "$2" --own-prs "$(own_prs "$2")")
  [[ " $1 " != *" desk:"* ]] || args+=(--desk-classes "$("$AQ_HOLD" classes | cut -f1)")
  aq_store check-tags "$1" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" "${args[@]}" || exit 1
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
