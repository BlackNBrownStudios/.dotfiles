# shellcheck shell=bash
# agent-queue lib/settle.sh: cancel, return, reclose and settle-after: closing an item and settling the after: chain behind it, with the cancel guard and the ask and answer settle steps.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# close_on <host> <tmux-close args...> -- tmux-close here, or on that fleet worker over ssh.
close_on() {
  local host="$1"; shift
  # 8>&-: this runs under the writer's lock, and an ssh ControlPersist master or tmux must not inherit it (take_lock).
  [ -n "$host" ] || { "$TMUX_CLOSE" "$@" 8>&-; return; }
  # shellcheck source=../lib/fleet-hosts.sh
  declare -F fleet_host_run >/dev/null || . "${FLEET_HOSTS_LIB:-$AQ_BIN/../lib/fleet-hosts.sh}"
  fleet_host_run "$host" tmux-close "$@" 8>&-
}

cmd_cancel() {
  local slug="${1:?usage: agent-queue cancel <slug> [--why <text>] [--as done|duplicate|moot] [--ask <id> | --quote <words>]}" f why="" ask="" quote="" as="" by
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --why | --ask | --as) cancel_opt "$1" "${2-}"; shift 2 ;;
      --quote) quote="$(oneline "${2:?--quote needs words the human typed}")"; shift 2 ;;
      *) die "usage: agent-queue cancel <slug> [--why <text>] [--as done|duplicate|moot] [--ask <id> | --quote <words>]" ;;
    esac
  done
  [ -z "$ask" ] || [ -z "$quote" ] || die "cancel takes --ask or --quote, not both"
  cancel_check "$why" "$as"
  by="$(cancel_who)"
  # Before the lock: said scans the session transcript, which must not hold every other writer.
  [ -z "$quote" ] || quote_check "$slug" "$quote"
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || { [ -z "$as" ] || echo "agent-queue: $slug has no item file, so --as $as is recorded nowhere and reap drops no row: notes ptask <project> drop <row id> --why \"$why\"" >&2
    cancel_record_only "$slug" "$why" "$by"; return; }
  cancel_guard "$f" "$ask" "$quote"
  cancel_row_check "$f" "$as" "$ask$quote"
  why="$(cancel_why "$why" "$ask" "$quote")"
  cancel_close "$f" "$why" "$by" "$(dead_cause "$f")" "" "$as"
  unlock
}

# drop <slug> (--dup-of <twin> | --done-by <PR>) --why <text> -- close an item whose evidence says it needs no run:
# <twin> is another live item (queued, running or in review) of the same project, or <PR> (owner/repo#N or a
# GitHub pull URL) is merged. The check is the proof, so work the human asked for closes with no ask and no --quote,
# which cancel_guard asks of any other cancel: 14 of 43 approvals in 7 days asked only whether to drop such an item
# (ar-8459). --why is required and names what is the same or what the PR did: the evidence proves the twin is live or
# the PR merged, never that it is this work, so the claim is the caller's and stays on the item as cancel_why:.
# It closes as cancelled with cancel_as: duplicate or done, so fleet-dispatch reap drops the board row with it
# (cancel_drop). agent-ask post refuses an approval for an item drop-evidence finds evidence for.
cmd_drop() {
  local usage="usage: agent-queue drop <slug> (--dup-of <live item slug> | --done-by <owner/repo#N>) --why <what is the same, or what the PR did>"
  local slug="${1:?$usage}" f tf why="" twin="" pr="" as note st
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --dup-of) twin="${2:?--dup-of needs the live item it duplicates}"; shift 2 ;;
      --done-by) pr="$(drop_pr "${2:?--done-by needs the merged PR}")" || exit 1; shift 2 ;;
      --why) why="${2:?--why needs a reason}"; shift 2 ;;
      *) die "$usage" ;;
    esac
  done
  [ -n "$twin$pr" ] || die "$usage"
  [ -z "$twin" ] || [ -z "$pr" ] || die "drop takes --dup-of or --done-by, not both"
  [ -n "$why" ] || die "drop needs --why: the evidence shows the twin is live or the PR merged, so say what is the same work or what the PR did"
  case "$why" in *$'\n'*) die "--why is one line" ;; esac
  if [ -n "$twin" ]; then
    [ "$twin" != "$slug" ] || die "$slug cannot duplicate itself"
    as=duplicate note="duplicate of $twin: $why"
  else
    st="$(pr_state "$pr" now || true)"
    [ "$st" = MERGED ] || die "$slug: --done-by $pr: that PR is ${st:-not readable} here, not MERGED: drop it once the PR merged"
    as=done note="done by $pr: $why"
  fi
  lock
  f="$(find_item "$slug" || true)"; [ -n "$f" ] || die "nothing active with slug $slug"
  if [ -n "$twin" ]; then
    # Under the lock, so a twin that closed since the argument was read is not the proof.
    tf="$(find_item "$twin" || true)"
    [ -n "$tf" ] || die "$slug: --dup-of $twin: $twin is not a live item (queued, running or in review), so it proves nothing: another item's PR that merged is --done-by"
    [ "$(fm_get "$tf" project)" = "$(fm_get "$f" project)" ] \
      || die "$slug: --dup-of $twin: $twin is a $(fm_get "$tf" project) item and $slug a $(fm_get "$f" project) one, so it is no duplicate"
  fi
  # The evidence proves the item needs no run, never that its own open PR has an owner.
  cancel_pr_guard "$f"
  cancel_close "$f" "$note" "$(cancel_who)" "$(dead_cause "$f")" "" "$as"
  unlock
}

# drop_pr <ref> -> owner/repo#N for a PR named as owner/repo#N or a GitHub pull URL. A bare number names no repo, so it is refused.
drop_pr() {
  local ref="$1"
  case "$ref" in
    *://*/pull/*) ref="$(sed -E 's#.*://[^/]+/([^/]+/[^/]+)/pull/([0-9]+).*#\1\#\2#' <<<"$ref")" ;;
  esac
  [[ "$ref" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$ ]] || die "--done-by takes owner/repo#N or a GitHub pull URL, not $1"
  printf '%s' "$ref"
}

# drop-evidence <slug> [--text <words>] -- what the words give for the active item, one line each: `dup-of <slug>` (a word
# that is another live item's slug of the same project) and `done-by <owner/repo#N>` (a merged PR they name, as owner/repo#N or
# a GitHub pull URL). The words are the ask's, so this is a lead for drop, never the proof it is the same work. Exit 1 when there
# is none or the item is not active. agent-ask post reads it to refuse an approval that drop already settles.
cmd_drop_evidence() {
  local slug="${1:?usage: agent-queue drop-evidence <slug> [--text <words>]}" f g text="" t found=1 proj have=""
  shift
  [ "${1:-}" != --text ] || text="${2-}"
  # The shared lock covers the item reads only: the PR states below ask gh, which the lock is never held across (lock_read).
  lock_read
  f="$(find_item "$slug" || true)"
  if [ -n "$f" ]; then
    have=1 proj="$(fm_get "$f" project)"
    while IFS= read -r t; do
      t="${t%.}"
      [ "$t" != "$slug" ] || continue
      g="$(find_item "$t" || true)"
      [ -n "$g" ] && [ "$(fm_get "$g" project)" = "$proj" ] && { echo "dup-of $t"; found=0; }
    done < <(grep -oE '[A-Za-z0-9][A-Za-z0-9_.+-]*[-0-9][A-Za-z0-9_.+-]*' <<<"$text" | sort -u | awk 'NR <= 40')
  fi
  unlock_read
  [ -n "$have" ] || return 1
  while IFS= read -r t; do
    [ "$(pr_state "$t" || true)" = MERGED ] && { echo "done-by $t"; found=0; }
  done < <({ grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+' <<<"$text"
             grep -oE '://[^/ ]+/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/pull/[0-9]+' <<<"$text" | sed -E 's#://[^/]+/([^/]+/[^/]+)/pull/([0-9]+)#\1\#\2#'; } | sort -u | awk 'NR <= 10')
  return "$found"
}

# cancel_close <file> <why> <by> <cause> <end> [<as>] -- close an active item as cancelled: its window or session
# when it owns one, then status, cancelled_by:, cancel_why:, cancel_as:, cancel_cause: and, for a return, end_reason:.
# The caller holds the lock and has checked <why>.
cancel_close() {
  local f="$1" why="$2" by="$3" cause="$4" end="$5" as="${6:-}" slug session server window host dest was origin
  slug="$(fm_get "$f" slug)"
  # `session:` is <server>:<tmux session>; a value with no server names nothing to kill.
  session="$(fm_get "$f" session)"; server="${session%%:*}"; window="$(fm_get "$f" window)"
  case "$session" in *:*) session="${session#*:}" ;; *) session='' ;; esac
  # A session on a fleet worker is closed there: here the same name is some other session.
  host="$(fm_get "$f" host)"
  was="$(state_of "$f")" origin="$(fm_get "$f" origin)"
  fm_set "$f" status cancelled
  fm_set "$f" finished "$(now_utc)"
  header_del "$f" end_reason
  cancel_stamp "$f" "$why" "$as"
  [ -z "$cause" ] || fm_set "$f" cancel_cause "$cause"
  [ -z "$end" ] || fm_set "$f" end_reason "$end"
  stamp_outcome "$f"
  dest="$(move_to "$f" "done")" || die "could not move $f"
  # A return says so in the chain record too, where the item file is no longer at hand.
  [ -z "$end" ] || why="$end: $why"
  item_event item-cancelled "$dest" --to done ${by:+--by "$by"} ${why:+--why "$why"}
  # Close what the item owns, after its event is written, so a close that ends the caller cannot lose
  # the record (ar-4902: four cancels that killed their caller left no item-cancelled line). Its window
  # when it recorded one (a hand start), its session only when fleet-dispatch made it (`origin:`), else
  # nothing. tmux-close spares world sessions.
  if [ -n "$session" ] && [ "$was" != queued ]; then
    # Never the caller's own: a session returning or cancelling its own item died mid-command, before what it
    # chained after (2026-11-24 22:45Z: dotfiles-agent-22 died in `return`, its `add --after` never ran, and
    # ar-5199 sat with no item for 2h, ar-5293). It winds itself down.
    if { [ -z "$host" ] || [ "$host" = "$(this_host)" ]; } && [ "$(own_session)" = "$server:$session" ]; then
      echo "agent-queue: left $server:$session open: it is the caller's own session, which winds itself down" >&2
    elif [ -n "$window" ]; then
      close_on "$host" -L "$server" window "$window" 2>/dev/null && echo "closed window $window of $session" ||
        echo "agent-queue: window $window was not open on $server" >&2
    elif [ -n "$origin" ]; then
      close_on "$host" -L "$server" session "$session" && echo "killed session $session" ||
        echo "agent-queue: session $session was not closed on $server" >&2
    else
      echo "agent-queue: left $server:$session open: a hand-started item that recorded no window owns no session" >&2
    fi
  fi
  echo "${end:-cancelled} $slug -> $dest"
}

# dead_cause <file> -> why an item about to be cancelled is already dead, from the file alone: the
# first slug in its after: that closed other than ok, and what that item recorded: its own
# cancel_cause: when it was itself a cascade, so the root cause is carried down a chain, else who closed
# it and why. Empty when no after: slug closed dead.
dead_cause() {
  local root s st pf c by why
  root="$(dead_root "$1")" || return 0
  s="${root% *}" st="${root#* }"
  pf="$(latest_done "$s")"
  c="$(fm_get "$pf" cancel_cause)"
  if [ -z "$c" ]; then
    by="$(fm_get "$pf" cancelled_by)" why="$(fm_get "$pf" cancel_why)"
    c="after $s closed $st${by:+ by $by}${why:+: $why}"
  fi
  printf '%s' "$c"
}

# dead_root <file> -> "<slug> <status>": the first slug in the item's after: that closed other than
# ok, the one its dead hold names (hold_for). Fails when none did.
dead_root() {
  local s AST
  for s in $(fm_get "$1" after); do
    after_status "$s"
    case "$AST" in ok | "") continue ;; esac
    printf '%s %s' "$s" "$AST"
    return 0
  done
  return 1
}

# chain_of <slug> <file> -> "<slug><TAB><file>" for the item and every queued item after: it,
# transitively, the item first: what a return takes with it. Only queued items wait on an item still
# open, so only they follow.
chain_of() { aq_store chain-of --slug "$1" --file "$2"; }

# reclose <board>:<key> -- the close a done item's move lost, made from its record: fleet-dispatch's orphan pass
# runs it on a started row no active item names, before the timer. A no-PR close is written on the host of the move,
# so a worker whose ~/.notes does not sync lost it (ar-6517: razer-laptop's notes sat in a merge conflict from
# 2026-11-25; about 30 rows were un-started at 72h, started by the fill, refused as finished, and orphaned again).
# A plan row, which no item's row: names, goes by the newest done item on its plan (plan_row_last_done): its close.
cmd_reclose() {
  local row="${1:?usage: agent-queue reclose <board>:<key>}" f rc=0 out close=close_row_on_item
  [ "${row#*:}" != "$row" ] || die "reclose: $row is not <board>:<key>"
  f="$(row_last_done "$row")"
  if [ -z "$f" ] || [ "$(fm_get "$f" status)" != ok ] || [ -n "$(fm_get "$f" pr)" ]; then
    f="$(plan_row_last_done "${row#*:}")" close=close_plan_rows_on_item
    [ -n "$f" ] && [ "$(fm_get "$f" status)" = ok ] || return 1
  fi
  row_reopened "$row" "$(fm_get "$f" finished)" "$(fm_get "$f" profile)" || rc=$?
  [ "$rc" != 0 ] || return 1
  [ "$rc" = 1 ] || return 2
  out="$("$close" "$(fm_get "$f" slug)" "$f")"
  [ -z "$out" ] || printf '%s\n' "$out"
  grep -qE -- ": board row ${row#*:} (closed\$|un-started, )" <<<"$out"
}

# plan_row_last_done <key> -> the newest done item on a plan whose `rows:` line names row <key>: a plan row is
# named by its plan, never by an item's row:, so its close lost (the item closed before ar-6517) is found here.
plan_row_last_done() {
  local l f p
  local -A has=()
  grep -H '^plan: ' "$AQ_DIR"/done/*/*.md 2>/dev/null | while IFS= read -r l; do
    f=${l%%:plan: *} p=$(plan_canon "${l#*:plan: }")
    [ -n "${has[$p]+x}" ] || { has[$p]=0; grep -qxF -- "$1" <<<"$(plan_rows "$p")" && has[$p]=1; }
    [ "${has[$p]}" = 0 ] || printf '%s\n' "$f"
  done | newest_done
}

# return <slug> --why <text> -- send an item back to its board: it closes as cancelled with end_reason:
# returned, its board row is un-started (the row holds the brief, so nothing goes with the item),
# and every queued item after: it goes back too, transitively, each with cancel_cause: naming the
# item returned. A plain cancel leaves those items dead (their
# after: closed cancelled), and a cleanup that cancelled the dead ones one by one lost about 40 chains on
# 2026-11-12 (ar-2299); a return takes the chain with it, so no item is left waiting on a closed one.
# --drop closes each row undelivered instead (`notes ptask drop`), the human's drop of a chain.
# shape_row_sig <project> <row id> -> a short hash of how an open row reads for shaping: its text, its tags dropped but
# the shaping ones (SHAPE_TAGS in takes.rs), and its detail lines but item: links; rc 1 when notes does not find it open (add_shape_sig, cmd_return).
# Rust: fleet src/queue/takes.rs.
shape_row_sig() { aq_story shape-sig --project "$1" --key "$2" || store_rc $?; }

# clear_shaping_row <row> <profile> <lane> -- a row shaped in place goes back without what shaping left on it: the
# `shaping` tag and the "Shape agent row" paragraph brief_to_row copied onto it (fleet-dispatch shape_brief). Left on, the
# row's next worker reads "Change no code" as its task and dispatch shapes it again (bk-343, ar-8899). Reads the row as it
# is now, so a row with neither is no write; a row whose only detail was the paragraph gets an empty brief, which notes
# writes as no detail lines. Fails when notes does, saying what stayed on the row.
# Match: fleet-dispatch shape_brief starts its text "Shape agent row " (fleet_dispatch_row_state.bats pins the lead).
# Called from unstart_row for the row a shaped-in-place return hands back.
clear_shaping_row() {
  local row=$1 prof=$2 flag=() feed flags kept had_tag had_para rc=0 p=${1%%:*} k=${1#*:}
  case "$3" in '' | agent) flag=(--owner agent) ;; esac
  feed="$(notes ${prof:+--profile "$prof"} board --json --id "$k" 2>/dev/null)" ||
    { echo "agent-queue: row $k on $p was not read, so its shaping paragraph stays on it" >&2; return 1; }
  flags="$(jq -er --arg p "$p" --arg k "$k" '
    first(.rows[]? | select(.project == $p and .id == $k)) // {}
    | [((.tags // []) | index("shaping") != null), ([(.details // [])[] | select(startswith("Shape agent row "))] | length > 0)]
    | map(tostring) | join("\u001f")' <<<"$feed" 2>/dev/null)" && [ -n "$flags" ] ||
    { echo "agent-queue: row $k on $p was not parsed, so its shaping paragraph stays on it" >&2; return 1; }
  IFS=$'\x1f' read -r had_tag had_para <<<"$flags"
  if [ "$had_para" = true ]; then
    kept="$(jq -r --arg p "$p" --arg k "$k" 'first(.rows[]? | select(.project == $p and .id == $k)) | [(.details // [])[] | select(startswith("Shape agent row ") | not)] | join("\n")' <<<"$feed")"
    notes ${prof:+--profile "$prof"} ptask "$p" "${flag[@]}" edit "$k" --allow-unbriefed "--brief=$kept" >/dev/null 2>&1 ||
      { echo "agent-queue: row $k on $p kept its \"Shape agent row\" paragraph: notes ${prof:+--profile $prof }ptask $p ${flag[*]} edit $k --allow-unbriefed --brief <its details without it>" >&2; rc=1; }
  fi
  if [ "$had_tag" = true ]; then
    notes ${prof:+--profile "$prof"} ptask "$p" "${flag[@]}" tag --remove shaping "$k" >/dev/null 2>&1 ||
      { echo "agent-queue: row $k on $p kept its #shaping tag: notes ${prof:+--profile $prof }ptask $p ${flag[*]} tag --remove shaping $k" >&2; rc=1; }
  fi
  return "$rc"
}

# --gate <tag> (a board gate tag, as `agent-queue gate` reads one) goes onto the item's row with the gates
# the item still waits on; each must be pending now, since a clear one holds nothing. A return of the
# caller's own item ($AGENT_QUEUE_ITEM) that keeps its row needs one: a session hands its row back
# because it waits on something, and a row with no gate is promoted again on the next pass (ar-7205:
# bk-266 started 45 times overnight, each run returning "blocked" with an answered ask and no gate). A
# shaping item (tag `shaping`) is the exception once its row reads otherwise than when it was added (shape_sig:,
# add_shape_sig): it hands back a row it rewrote, to be picked; one left as it was would be shaped again (ar-8042).
# An item with no row is filed a new one on its project's board with the same gates (return_chain, ar-10197).
cmd_return() {
  local usage="usage: agent-queue return <slug> --why <text> [--ask <id>] [--gate <tag>]... [--drop]"
  local slug="${1:?$usage}" why="" ask="" drop="" f g s t st gw
  local -a gtags=()
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --why) why="${2:?--why needs a reason}"; shift 2 ;;
      --ask) ask="${2:?--ask needs an ask id}"; shift 2 ;;
      --gate) gtags+=("${2:?--gate needs a board gate tag}"); shift 2 ;;
      --drop) drop=1; shift ;;
      *) die "$usage" ;;
    esac
  done
  [ -n "$why" ] || die "a return says why: $usage"
  cancel_check "$why"
  [ -z "$drop" ] || [ "${#gtags[@]}" -eq 0 ] || die "--drop closes the rows, so --gate has nothing to gate"
  local AQ_RETURN_GATES="" own="" AQ_SHAPED_ROW=""
  [ "${#gtags[@]}" -eq 0 ] || { own="$(find_item "$slug")"; [ -z "$own" ] || own="$(item_row "$own")"; }
  for t in "${gtags[@]}"; do
    # A queue hold tag (ask:<id>=<option>+<option>) names the same gate: its board form (gate_board_tag).
    t="${t#\#}"; ! gate_board_tag "$t" || t=$GB
    # A row gated after itself waits on its own close, which never comes; its open row reads pending.
    [ -z "$own" ] || [ "$t" != "after/${own#*:}" ] || die "cannot return $slug behind $t: that is its own row, which would wait on itself for good"
    gw="$( (cmd_gate --json "$t") 2>/dev/null)"
    IFS=$'\x1f' read -r st gw < <(jq -r '[.state, .why] | join("\u001f")' <<<"$gw" 2>/dev/null)
    case "$st" in
      pending) [[ " $AQ_RETURN_GATES " == *" $t "* ]] || AQ_RETURN_GATES+="${AQ_RETURN_GATES:+ }$t" ;;
      clear) die "cannot return $slug behind $t: that gate is already clear${gw:+ ($gw)}, so its row would start again on the next pass; name a gate that still waits" ;;
      dead) die "cannot return $slug behind $t: that gate can never clear${gw:+ ($gw)}" ;;
      '') die "cannot return $slug behind $t: agent-queue gate could not read it; try again once notes answers" ;;
      *) die "cannot return $slug behind $t: not a board gate tag (after/<row id>, ask/<id>, at/<YYYY-MM-DD>/<HHMM>, hold/<resource>, rbw/<folder>/<name>, pr/<owner>/<repo>/<N>, nightly/<repo>, outbox/<slug>)" ;;
    esac
  done
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  local row; row="$(item_row "$f")"
  local boarded=$row; ! return_files_row "$f" || boarded=new
  [ -z "$AQ_RETURN_GATES" ] || [ -n "$boarded" ] ||
    die "cannot return $slug behind $AQ_RETURN_GATES: it has no board row to carry a gate, and none is filed for it (its project has no lab sheet, or its filer $(fm_get "$f" from) files it again)"
  # A shaping item (fleet-dispatch route_rows tags it `shaping`) that rewrote its row in place waits on nothing: its
  # return hands dispatch a new row to judge, so it needs no gate (ar-8042: sessions gated it at/ a few minutes out).
  # Its row must read otherwise than when it was added, or the next pass shapes it again, as ar-7205 refuses.
  if [ -z "$drop$AQ_RETURN_GATES" ] && [ "${AGENT_QUEUE_ITEM:-}" = "$slug" ] && [ -n "$row" ] &&
    [[ " $(fm_get "$f" tags) " == *" shaping "* ]]; then
    local was now_sig; AQ_SHAPED_ROW=$row; was="$(fm_get "$f" shape_sig)"
    now_sig="$(shape_row_sig "${row%%:*}" "${row#*:}")" ||
      die "cannot return shaping item $slug with no --gate: its row ${row#*:} on ${row%%:*} was not read; try again once notes answers"
    [ -n "$was" ] || die "cannot return shaping item $slug with no --gate: how its row read when it was added was not recorded (no shape_sig:), so name what it waits on with --gate"
    [ "$was" != "$now_sig" ] ||
      die "cannot return shaping item $slug with no --gate: its row ${row#*:} reads as it did when shaping began, so the next pass would shape it again. Rewrite it in place (S or M with a brief), split it (agent-queue move $slug done --status ok), or name what it waits on with --gate"
  elif [ -z "$drop$AQ_RETURN_GATES" ] && [ "${AGENT_QUEUE_ITEM:-}" = "$slug" ] && [ -n "$boarded" ]; then
    die "cannot return $slug from its own session with no --gate: its row would start again on the next pass. Name what it waits on: --gate after/<row id> (a row that must close first), outbox/<slug> (a blocker you filed to the outbox with notes ptask --owner agent add, which carries #from/<slug>, marked #why/blocks-work so no other line from this item takes its place: the row waits until triage files it, then on its row), ask/<id> (an open ask, for a decision only the human makes), hold/<resource> or at/<YYYY-MM-DD>/<HHMM>"
  fi
  [ -z "${AQ_RETURN_QUEUED:-}" ] || [ "$(state_of "$f")" = queued ] || die "$slug is $(state_of "$f") now, not queued: not returned"
  # Name the whole chain before closing any of it: a closed item no longer reads as a dependency.
  local -a chain=() files=()
  while IFS=$'\t' read -r s g; do chain+=("$s") files+=("$g"); done < <(chain_of "$slug" "$f")
  return_chain "$slug" "$why" "$ask" "$drop"
}

# return_chain <slug> <why> <ask> <drop> [<failed slug> <cause>] -- cmd_return's work on the items the caller
# named in its chain and files arrays, under the lock it holds; lets the lock go. With no failed slug the chain
# is <slug> and the items after it, the first keeping the cause it was already dead by. With one (settle-after)
# the chain is only the items after that failed item, each recording <cause>, and a row's wait on the failed
# item's row is kept (AQ_KEEP_AFTER, pending_gates): its row runs again, and they start once it lands.
return_chain() {
  local slug=$1 why=$2 ask=$3 drop=$4 failed=${5-} fcause=${6-} by i cause g
  # The failed item stays an after: of the items it returns only when it has a row to run again; without one it is settled.
  local AQ_KEEP_AFTER=""
  [ -z "$failed" ] || [ -z "$(item_row "$(latest_done "$failed")")" ] || AQ_KEEP_AFTER=$failed
  by="$(cancel_who)"
  local -a rows=() profs=() lanes=() taken=() fresh=() afters=()
  for i in "${!chain[@]}"; do
    rows+=("$(item_row "${files[i]}")") profs+=("$(fm_get "${files[i]}" profile)") lanes+=("$(fm_get "${files[i]}" owner)")
    taken+=("$(item_takes "${files[i]}" | paste -sd' ')") afters+=("$(fm_get "${files[i]}" after)")
    fresh+=("$([ -n "$drop" ] || ! return_files_row "${files[i]}" || echo 1)")
  done
  # An item with a board row, old or new, goes back to it with its brief, so a plain return of it is not held.
  # The cancel guard holds the rest, every item before the first closes: --drop closes the rows undelivered,
  # and an item with no row that none is filed for (return_files_row) would leave the human's work nowhere.
  for i in "${!chain[@]}"; do
    [ -z "$drop" ] && [ -n "${rows[i]}${fresh[i]}" ] || cancel_guard "${files[i]}" "$ask"
  done
  why="$(cancel_why "$why" "$ask")"
  # What each item still waits on goes back onto its row, worked out before any item closes: a
  # follower's after: names an item still live here. One that has no board form refuses the return.
  local -a gates=()
  local gt
  for i in "${!chain[@]}"; do
    gt=""
    if [ -z "$drop" ] && [ -n "${rows[i]}${fresh[i]}" ]; then gt="$(return_gates "${files[i]}" " ${chain[*]} ")" || exit 1; fi
    # The root also takes the gates its return named (cmd_return --gate), each once.
    if [ "$i" -eq 0 ] && [ -z "$failed" ]; then
      for g in ${AQ_RETURN_GATES-}; do [[ " $gt " == *" $g "* ]] || gt+="${gt:+ }$g"; done
    fi
    gates+=("$gt")
  done
  for i in "${!chain[@]}"; do
    # The root keeps the cause it was already dead by, if any; each follower names the item returned, or
    # the failed item it waited on.
    if [ -n "$failed" ]; then cause=$fcause
    elif [ "$i" -eq 0 ]; then cause="$(dead_cause "${files[i]}")"; else cause="returned with $slug"; fi
    cancel_close "${files[i]}" "$why" "$by" "$cause" returned
  done
  # notes writes the rows and may call agent-queue: the lock goes first, as in cmd_move (ar-3025).
  unlock
  # A row that stays started reads as an orphan with no item: say so and exit 1, as reopen does.
  local rc=0 did=un-started; local -A filed=()
  [ -z "$drop" ] || did=dropped
  for i in "${!chain[@]}"; do
    # A row the item took goes back to its sheet un-started, never dropped (a human's row is not the item's to
    # drop), unless another live item took it since (unstart_takes).
    [ -z "${taken[i]}" ] || unstart_takes ${taken[i]} || { echo "agent-queue: ${chain[i]} is returned, but a row it took stayed started: ${taken[i]}" >&2; rc=1; }
    if ! gates[i]="$(filed_afters "${afters[i]}" "${gates[i]}")" && [ -n "${fresh[i]}" ]; then
      filed[${chain[i]}]=- rc=1
      echo "agent-queue: ${chain[i]} is returned, but no board row was filed for it: an item it waits on got none, so file both by hand from $(latest_done "${chain[i]}")" >&2
    elif [ -n "${fresh[i]}" ]; then return_file_row "$(latest_done "${chain[i]}")" "${gates[i]}" || rc=1
    elif [ -n "${rows[i]}" ]; then return_row_back "$i" || rc=1; fi
  done
  return "$rc"
}

# return_row_back <i> -- return_chain's item <i> back on its board row: the gates go on while the row is still
# started, so no pass can pick it open without them, then the row is un-started (or dropped). rc 1, said, when
# the row did not take its gates (it stays started rather than open with nothing to wait on) or was not moved.
# Reads return_chain's chain, rows, profs, lanes, gates, drop, why and did.
return_row_back() {
  local i=$1
  # shellcheck disable=SC2086 # gates[i] is a space-separated list of hashtags
  if [ -n "${gates[i]}" ] && ! gate_row "${rows[i]}" "${profs[i]}" "${lanes[i]}" ${gates[i]}; then
    echo "agent-queue: ${chain[i]} is returned, but its board row ${rows[i]#*:} on ${rows[i]%%:*} did not take its gates, so it stays started: $GATE_HINT, then un-start it" >&2
    return 1
  fi
  unstart_row "${rows[i]}" "${profs[i]}" "${lanes[i]}" ${drop:+"$why"} ||
    { echo "agent-queue: ${chain[i]} is returned, but its board row ${rows[i]#*:} on ${rows[i]%%:*} was not $did: $UNSTART_HINT" >&2; return 1; }
}

# filed_afters <after> <gates> -> <gates> plus after/<id> for each slug of <after> return_chain's filed[] holds:
# return_gates leaves out an after: item of the chain with no row, and one that got its new row here is waited on
# by that row's id (chain_of names an item before the items after it). rc 1 when one of them was to get a row and
# did not (filed[<slug>] is -), so nothing can carry that wait.
filed_afters() {
  local g out=$2 rc=0
  for g in ${1//,/ }; do
    case "${filed[$g]-}" in
      "") ;;
      -) rc=1 ;;
      *) [[ " $out " == *" after/${filed[$g]} "* ]] || out+="${out:+ }after/${filed[$g]}" ;;
    esac
  done
  printf '%s' "$out"
  return "$rc"
}

# return_file_row <done file> <gates> -- a returned item with no row, closed to <done file>, filed as a new row on
# its project's board, kept un-started and gated by <gates> (board gate tags, space-separated), as an add held on
# the board is (add's overflow_row): dispatch promotes it once they clear. Says where it went; rc 1, with the
# command to file it by hand, when nothing was filed. return_chain's filed[<slug>] gets the new row's id, or -
# when none was filed. The human's work (human_work) is filed as their want, as add's keep files it.
return_file_row() {
  local f=$1 slug proj task out board id want=""
  slug="$(fm_get "$f" slug)" proj="$(fm_get "$f" project)" task="$(fm_body "$f")" filed[$slug]=-
  ! human_work "$(fm_get "$f" from)" "$(fm_get "$f" tags)" || want=human
  out="$(aq_story file-story --map "$AQ_MAP" --project "$proj" --title "$(awk 'NF { print; exit }' <<<"$task")" \
    --priority "$(fm_get "$f" priority)" --body "$task" --tags "$(fm_get "$f" tags)" --plan "$(fm_get "$f" plan)" \
    --want "$want" --keep keep --gates "$2")" || out=""
  case "$out" in
    *$'\t'*$'\t'*)
      IFS=$'\t' read -r board _ id <<<"${out%%$'\n'*}"
      filed[$slug]=$id
      echo "agent-queue: $slug is returned to its new board row $id on $board${2:+, waiting on $2}" >&2 ;;
    inbox*) echo "agent-queue: $slug is returned to the outbox: notes sent its row there for triage" >&2 ;;
    *) echo "agent-queue: $slug is returned, but no board row was filed for it on ${proj:-its project}: file it by hand from $f (notes ptask $proj --owner agent add \"<its task>\"${2:+ #${2// / #}})" >&2
      return 1 ;;
  esac
}

# settle-after <slug> [<ask id>] | --all -- the queued items after: an item that closed failed (chain_of, the
# failed item left out), which hold_for reads as dead for good (ar-6144). They go back to their board rows,
# each still waiting on the failed item's row (#after/<its id>, return_chain), when that row runs again on
# its own: the failed item has a row, every item after it has one, none is the human's work (human_work), and
# the row has tries left (settle_tries). Each closes returned, its cancel_cause naming the failed item, and
# the record says "returned: <slug> failed". Otherwise one ask is filed for the chain (settle_ask): its id
# goes on each item as dead_ask:, so a later call files none while it is pending and acts on its answer
# once answered (return, retry, drop); the ask's resume runs this again with its id. Before any of that, a live
# item that took over the failed one's PR takes the items waiting on it, with no return and no ask (settle_regate),
# and a chain of validate items closes cancelled with no ask (settle_validates). A slug live again, closed
# other than failed, or with nothing after it, is left alone. --all runs it for each failed slug a queued
# item's dead hold names: the tick's guard (fleet-dispatch reap) for a failed close that settled nothing.
cmd_settle_after() {
  local usage="usage: agent-queue settle-after <slug> [<ask id>] | --all"
  [ "${1:-}" != --all ] || { settle_after_all; return; }
  local slug="${1:?$usage}" aid="${2:-}" g i have="" row end left="" why="" rowless="" human="" SF
  local -a chain=() files=()
  # A slug still queued is no failed close: its own ask may be dead (settle_dead_ask), which leaves any other alone.
  [ -z "$(find_item "$slug")" ] || { settle_dead_ask "$slug" "$aid"; return; }
  # One settle at a time, from the check for an ask to its stamp: the move's own settle and a reap tick's
  # --all in the seconds an ask takes to post would each file one. A settle that waits past LOCK_WAIT
  # leaves the chain to the one running, and the next tick reads what it did.
  mkdir -p "$AQ_DIR" && exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 ||
    { echo "agent-queue: another settle-after holds $AQ_DIR/.settle.lock, so $slug is left to it" >&2; return 0; }
  lock
  settle_chain "$slug" || { unlock; return 0; }
  # No return and no ask: another live item took over the failed one's PR, so the items waiting on it wait on that item
  # now (settle_regate), or the chain is validate items, which have nothing left to review (settle_validates_drop).
  if settle_regate "$slug"; then unlock; return 0; fi
  ! settle_validates || { settle_validates_drop "$slug"; return; }
  have="$(settle_have)"
  row="$(item_row "$SF")" end="$(fm_get "$SF" end_reason)"
  for i in "${!files[@]}"; do
    [ -n "$(item_row "${files[i]}")" ] || rowless+=" ${chain[i]}"
    ! human_work "$(fm_get "${files[i]}" from)" "$(fm_get "${files[i]}" tags)" || human+=" ${chain[i]}"
  done
  unlock
  # An ask filed before this close was about an earlier failure of <slug> (a repeat that failed again): it decides nothing now.
  [ -z "$have" ] || [ "$(ask_created "$have")" -ge "$(date -d "$(fm_get "$SF" finished)" +%s 2>/dev/null || echo 0)" ] || have=""
  # A resume names its ask: one the chain no longer waits on is spent.
  [ -z "$aid" ] || [ "$aid" = "$have" ] || return 0
  if [ -n "$have" ]; then
    case "$(ask_pending "$have")" in
      "") SETTLE_RESUME=$aid settle_answer "$slug" "$have"; return ;;
      # Cancelled or gone, it decides nothing: ask again.
      cancelled* | "no such ask") ;;
      *) settle_stamp "$slug" "$have"; return 0 ;;
    esac
  fi
  [ -n "$row" ] || why="$slug has no board row to run again"
  [ -z "$rowless" ] || why="${rowless# } has no board row to go back to"
  [ -z "$human" ] || why="${human# } is work the human asked for"
  if [ -z "$why" ]; then
    left="$(settle_tries "$SF")"
    [ "$left" != 0 ] || why="its row ${row#*:} has no tries left"
  fi
  [ -z "$why" ] || { settle_ask "$slug" "$why" "$row" "$rowless" "$end"; return; }
  [ -n "$left" ] || echo "agent-queue: the tries left on $slug's row ${row#*:} could not be read (fleet-dispatch row-tries), so the items after it go back to the board, where that row's own retry gate still holds it" >&2
  local err rc=0
  # A return files no ask, and settle_chain re-reads the chain under the queue lock: the settle lock goes.
  exec 9>&-
  err="$(scratch_mktemp)" || { echo "agent-queue: no scratch dir for the return of $slug's chain, so it is left queued" >&2; return 1; }
  ( lock; settle_chain "$slug" || { unlock; exit 0; }
    return_chain "$slug" "$slug failed" "" "" "$slug" "$(settle_cause "$slug" "$end")" ) 2>"$err" || rc=$?
  why="$(grep -m1 . "$err")"; cat "$err" >&2; rm -f "$err"
  [ "$rc" != 0 ] || return 0
  # A return that refused before closing anything (an after: with no board form) leaves the items queued: ask, or every tick refuses again.
  exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 && [ -z "$(settle_have "$slug")" ] &&
    settle_ask "$slug" "returning them failed: ${why#agent-queue: }" "$row" "$rowless" "$end" || true
  return "$rc"
}

# settle_taker <slug> -> the live item that took over the failed <slug>'s work, if any: another active item of
# the same project, outside the caller's chain, that lists a PR the failed item listed (pr: or open_pr:), else
# one that names #of/<slug> in its brief and lists a PR. A PR either side marks partial: yes is shared by design
# (a multi-phase PR), so it is no takeover. The caller holds the lock and has SF and chain from settle_chain. An
# item that already closed ok is not searched (done/ is large and the tick is frequent); a miss falls to the
# return or the ask. Every active item is read in one awk pass (TAKER_AWK): this runs under the exclusive lock on
# each reap tick, and forks per item held it past LOCK_WAIT with ~290 items under load (ar-10204).
settle_taker() {
  local slug=$1 proj prs t s st p tp part of via="" fl=()
  proj="$(fm_get "$SF" project)"
  prs=" $(fm_get "$SF" pr) $(fm_get "$SF" open_pr) "
  [ -z "$(fm_get "$SF" partial)" ] || prs=" "
  for st in queued running review; do mapfile -t -O "${#fl[@]}" fl < <(items_in "$AQ_DIR/$st"); done
  while IFS=$'\x1f' read -r s p tp part of; do
    [ "$s" != "$slug" ] && [ "$p" = "$proj" ] || continue
    case " ${chain[*]} " in *" $s "*) continue ;; esac
    [[ "$tp" == *[![:space:]]* ]] && [ -z "$part" ] || continue
    for t in $tp; do [[ "${prs,,}" != *" ${t,,} "* ]] || { printf '%s' "$s"; return 0; }; done
    [ -n "$via" ] || [ "$of" != 1 ] || via=$s
  done < <(LC_ALL=C awk -v of="#of/$slug" "$COMMENTS_AWK$TAKER_AWK" "${fl[@]}" /dev/null 2>/dev/null)
  [ -n "$via" ] && printf '%s' "$via"
}

# TAKER_AWK: for each item file operand, in order, one line of \037-joined fields: slug, project, "<pr> <open_pr>",
# partial (each the header's first value, as fm_get reads it), and 1 when the body (fm_body: the comment block cut)
# or tags hold the word `of` (words split on anything but A-Za-z0-9#/_.-), else 0. An empty file prints nothing.
TAKER_AWK='function emit(  t) { if (!started) return; cm_split(b); t = " " CM_TASK " " h["tags"] " "; gsub("[^A-Za-z0-9#/_.-]", " ", t)
  printf "%s\037%s\037%s %s\037%s\037%d\n", h["slug"], h["project"], h["pr"], h["open_pr"], h["partial"], index(t, " " of " ") ? 1 : 0 }
FNR == 1 { emit(); started = 1; split("", h); b = ""; n = 0; body = 0 }
body { b = b (n++ ? "\n" : "") $0; next } $0 == "---" { body = 1; next }
{ if (match($0, /^[^:]+:/)) { k = substr($0, 1, RLENGTH - 1); if (!(k in h)) { v = substr($0, RLENGTH + 1); sub(/^ +/, "", v); h[k] = v } } }
END { emit() }'

# settle_regate <slug> -- re-gate each queued item that waits directly on the failed <slug> onto its taker
# (settle_taker): the <slug> in its after: becomes the taker, and the record gets an item-set line. Every item
# in the chain loses its dead_ask:. A plan phase's after: is marked by hand (after_by_hand, as cmd_set does), so
# the next phases-resolve does not write the failed phase back. Returns 0 when a taker was found and every write
# took, 1 otherwise (the caller then goes on to the return or the ask). The caller holds the lock and has settled
# the chain (settle_chain). A pending ask the dead hold filed earlier is left to its resume, which finds nothing
# waiting.
settle_regate() {
  local slug=$1 taker i w new rc=0
  taker="$(settle_taker "$slug")" || return 1
  for i in "${!files[@]}"; do
    waits_on "${files[i]}" "$slug" || continue
    new=""
    for w in $(fm_get "${files[i]}" after); do
      [ "$w" != "$slug" ] || w=$taker
      new+="${new:+ }$w"
    done
    new="$(word_list "$new")"
    fm_set "${files[i]}" after "$new" || { rc=1; continue; }
    [ -z "$(fm_get "${files[i]}" phase_keys)" ] || fm_set "${files[i]}" after_by_hand yes || rc=1
    item_event item-set "${files[i]}" --why "after=$new: $slug failed, $taker took over its PR" || true
    echo "re-gated ${chain[i]} onto $taker, which took over the PR of failed $slug"
  done
  settle_unstamp || rc=1
  return "$rc"
}

# settle_unstamp -- every item in the caller's chain loses its dead_ask:, so the next settle-after asks afresh. The
# caller holds the lock and has settled the chain (settle_chain); returns 1 when a write did not take.
settle_unstamp() {
  local g rc=0
  for g in "${files[@]}"; do [ -z "$(fm_get "$g" dead_ask)" ] || header_del "$g" dead_ask || rc=1; done
  return "$rc"
}

# settle_validates -- every item in the caller's chain is a validate item (tag validate) that is not the human's work,
# so a drop needs no ask: a validate item reviews one head of the PR of the item it waits on, which failed, and a later
# landing of that PR files its own (fleet-dispatch validate files one again once the last closed with no verdict);
# cancel_guard refuses to drop the human's work with no ask. The caller holds the lock and has settled the chain.
settle_validates() {
  local g
  for g in "${files[@]}"; do
    [[ " $(fm_get "$g" tags) " == *" validate "* ]] && ! human_work "$(fm_get "$g" from)" "$(fm_get "$g" tags)" || return 1
  done
}

# settle_validates_drop <slug> -- drop the validate chain after the failed <slug> with no ask, each item's own row
# with it (the row its add filed, not the failed item's): un-started instead, it would be judged and filed again
# behind the same failed item. A keep answer held four of them for good from 12-07 (ar-10081). The caller holds
# both locks (settle_validates); both go.
settle_validates_drop() {
  unlock; exec 9>&-
  ( lock; settle_chain "$1" || { unlock; exit 0; }
    return_chain "$1" "$1 failed, so there is nothing left to validate" "" 1 "$1" "$(settle_cause "$1" "$(fm_get "$SF" end_reason)")" )
}

# ask_created <id> -> when the ask was filed, as epoch seconds; 0 when that cannot be read.
ask_created() {
  local f c
  f="$(compgen -G "$AQ_ASKS/*/$1.md" | awk 'NR == 1')"
  [ -n "$f" ] && c="$(sed -n '/^created: /{s///p;q;}' "$f")" && date -d "$c" +%s 2>/dev/null || echo 0
}

# settle_have [<slug>] -> the dead_ask: one of the items after the failed <slug> names, if any; with no slug, of
# the caller's files array, under the lock it holds.
settle_have() {
  local g SF
  if [ -n "${1-}" ]; then
    local -a chain=() files=()
    lock_read; settle_chain "$1" || { unlock_read; return 0; }; unlock_read
  fi
  for g in "${files[@]}"; do fm_get "$g" dead_ask | grep . && return 0; done
  return 0
}

# settle_cause <slug> <end> -> the cancel_cause of an item returned after the failed <slug>.
settle_cause() { printf 'returned with %s, which closed failed%s' "$1" "${2:+ (end $2)}"; }

# settle_chain <slug> -> fills the caller's chain and files arrays with the queued items after: the done-failed
# item <slug> (chain_of, <slug> left out) and sets SF to its file; fails when <slug> is live again, did not
# close failed, or nothing waits on it. The caller holds the lock.
settle_chain() {
  local s g
  chain=() files=()
  [ -z "$(find_item "$1")" ] || return 1
  SF="$(latest_done "$1")"
  [ -n "$SF" ] && [ "$(fm_get "$SF" status)" = failed ] || return 1
  while IFS=$'\t' read -r s g; do [ "$s" = "$1" ] || { chain+=("$s"); files+=("$g"); }; done < <(chain_of "$1" "$SF")
  [ "${#chain[@]}" -gt 0 ]
}

# settle_tries <failed file> -> the tries its row has left after this failure, as fleet-dispatch's retry gate
# counts them (row-tries: DISPATCH_FIX_TRIES less the failures since the row's last `cleared`, 0 once one holds
# it), or nothing when that cannot be read. This failure counts unless its end says nothing about the model
# (unrated_end) or it was a return, as settle_row records it.
settle_tries() {
  local row lane end n
  row="$(item_row "$1")" lane="$(fm_get "$1" owner)" end="$(fm_get "$1" end_reason)"
  n="$(fleet-dispatch row-tries "${row%%:*}" "${lane:-agent}" "${row#*:}" "$(fm_get "$1" slug)" </dev/null 2>/dev/null 9>&-)"
  [[ "$n" =~ ^[0-9]+$ ]] || return 0
  unrated_end "$end" || [ "$end" = returned ] || [ "$n" -eq 0 ] || n=$((n - 1))
  printf '%s' "$n"
}

# settle_ask <slug> <why> <row> <rowless> <end> -- file the chain's one ask: return (every item after it has a
# row) or retry, and drop. Its resume runs settle-after with the ask id; settle_stamp marks the items. There is no
# keep: an item kept behind a failed one waited until someone queued that one again, which nobody did, and the judge
# answered keep because it was recommended (ar-10081). Retry queues the failed item again (reopen --queue), so the
# items start once it lands; it is recommended once, while its row has tries left, and never after a retry that
# failed again (settle_retry:), so a chain is not held on an item that keeps failing.
settle_ask() {
  local slug=$1 why=$2 row=$3 rowless=$4 end=$5 SF title note list n opts rec ctx q aid again
  local -a chain=() files=()
  lock_read
  settle_chain "$slug" || { unlock_read; return 0; }
  unlock_read
  title="$(fm_get "$SF" title)"; [ -n "$title" ] || title="$(fm_body "$SF" | awk 'NR==1')"
  note="$(fm_get "$SF" note)"
  list="${chain[*]}" n=${#chain[@]}
  if [ -z "$rowless" ]; then
    local wait="no longer waiting on $slug, which has no row"
    [ -z "$row" ] || wait="each waiting on the row ${row#*:} of $slug to land"
    [[ "$why" != *"no tries left"* ]] || wait+=", which its failures hold until the ask about that row is answered retry"
    opts="return=send $list back to their board rows, $wait, to be judged and started again"
    rec=return
  else
    again="$(fm_get "$SF" settle_retry)"
    opts="retry=queue $slug again as it is, so $list start once it lands${again:+ (it failed again after the retry ask $again answered)}"
    rec=drop
    [ -n "$again" ] || { [ -n "$row" ] && [ "$(settle_tries "$SF")" = 0 ]; } || rec=retry
  fi
  opts+="|drop=drop $list from the queue and close their board rows undelivered"
  ctx="A queue item is one task an agent session works; a board row is that task's line on the board, which dispatch turns into an item. $slug (${title:0:120}) closed failed${end:+ (end $end)}${note:+: ${note:0:200}}. The $n queued items after it ($list) start only once it lands, so as they are they never start. They were not sent back on their own because $why."
  q="$slug failed: what happens to the $n queued items waiting on it?"
  aid="$(settle_post "$slug" "$SF" "$opts" "$rec" "the items wait on $slug for good" "$ctx" "$q")" ||
    { echo "agent-queue: the ask for the $n items after failed $slug did not post ($aid), so they stay as they are for the next settle-after" >&2; return 1; }
  settle_stamp "$slug" "$aid"
  echo "asked $aid: $slug failed, $n items after it ($list)"
}

# settle_post <slug> <file> <options> <recommend> <why> <context> <question> -> the id of the gate ask a settle files
# about the chain of <slug>, in <file>'s project and profile, its resume running settle-after <slug> with that id;
# fails printing why it did not post.
settle_post() {
  local prof err aid
  prof="$(fm_get "$2" profile)"
  err="$(scratch_mktemp)" || { echo "no scratch dir for agent-ask's stderr"; return 1; }
  aid="$(env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM -u TMUX -u TMUX_PANE -u AGENTCTL_NAME \
    AGENT_ASK_ROOT="$AQ_ASKS" PROJECT_MAP_FILE="$AQ_MAP" "$AQ_ASK" post --kind gate --project "$(fm_get "$2" project)" \
    ${prof:+--profile "$prof"} \
    --options "$3" --recommend "$4" --why "nothing else decides it: $5" \
    --context "$6" --resume "run: agent-queue settle-after $1" -- "$7" </dev/null 2>"$err" 8>&- 9>&- | tail -n 1)"
  if ! [[ "$aid" =~ ^[A-Za-z0-9_-]+$ ]]; then grep -m1 . "$err"; rm -f "$err"; return 1; fi
  rm -f "$err"
  printf '%s' "$aid"
}

# settle_stamp <slug> <ask id> -- each queued item after the failed <slug> that does not name the ask yet gets
# dead_ask: <id>, and the record an item-set line for it (the queue stage takes only item-* actions, flow.json).
settle_stamp() {
  local slug=$1 aid=$2 i SF
  local -a chain=() files=()
  lock
  settle_chain "$slug" || { unlock; return 0; }
  for i in "${!files[@]}"; do
    [ "$(fm_get "${files[i]}" dead_ask)" != "$aid" ] || continue
    fm_set "${files[i]}" dead_ask "$aid"
    item_event item-set "${files[i]}" --why "dead_ask=$aid: $slug failed"
  done
  unlock
}

# settle_answer <slug> <ask id> -- act on the answered ask of the chain after the failed <slug>: return sends
# the items back to their rows, drop closes them and their rows (cancel_guard reads the ask), retry queues the failed
# item again (reopen --queue), the items keeping their after: on it, then stamps it settle_retry: <ask id>
# once it is queued, so a reopen that refused leaves no stamp for a retry that never ran. Each item loses its dead_ask:
# first, so a retry that does not take, or fails again, is asked afresh. keep, the option asks
# offered before ar-10081, which left them waiting for good, only takes their dead_ask: off, so the next settle-after
# asks again with these options. An answer that picks no option is said, and leaves them.
settle_answer() {
  local slug=$1 aid=$2 pick ans SF
  local -a chain=() files=()
  exec 9>&-
  settle_pick "$aid" return drop retry keep
  case "$pick" in
    keep)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }; settle_unstamp; rc=$?; unlock; exit "$rc" ) ;;
    retry)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }
        settle_unstamp || { unlock; exit 1; }
        unlock
        ( cmd_reopen "$slug" --queue --why "retry: ask $aid on the ${#chain[@]} items after it" ); rc=$?
        lock; f="$(find_item "$slug")"; [ -z "$f" ] || fm_set "$f" settle_retry "$aid" || rc=1; unlock; exit "$rc" ) ;;
    return | drop)
      ( lock; settle_chain "$slug" || { unlock; exit 0; }
        return_chain "$slug" "$slug failed" "$aid" "$([ "$pick" = return ] || echo 1)" "$slug" "$(settle_cause "$slug" "$(fm_get "$SF" end_reason)")" ) ;;
    # Said on the ask's resume, the call that names it, not on every tick after: it is kept until settled by hand.
    *) [ -z "${SETTLE_RESUME-}" ] || echo "agent-queue: ask $aid on the items after failed $slug is answered '${ans:-nothing}', which picks none of its options, so they stay queued: settle them by hand (agent-queue return <slug> --why <why>)" >&2 ;;
  esac
}

# settle_pick <ask id> <option>... -- sets the caller's pick to the option the answered ask picks: its answer's first
# word when that is one of <option>, else the one option agent-ask answer-names finds in it, else nothing; and ans
# to that first word.
settle_pick() {
  local aid=$1 f names o
  shift
  f="$(compgen -G "$AQ_ASKS/*/$aid.md" | awk 'NR == 1')"
  ans="$(sed -n '/^answer: /{s///p;q;}' "$f")"; ans="${ans%% *}"; ans="${ans%[.,;:!]}"
  for o in "$@"; do [ "${ans,,}" != "$o" ] || { pick=$o; return 0; }; done
  names="$(AGENT_ASK_ROOT="$AQ_ASKS" "$AQ_ASK" answer-names "$aid" 2>/dev/null)" pick=""
  [ "$(grep -c . <<<"$names")" != 1 ] || pick="${names,,}"
}

# settle_after_all -- settle-after for each failed slug the dead hold of a queued item names (dead_root), then
# settle_dead_ask for each queued item whose own ask: hold is dead (dead_ask_tag).
settle_after_all() {
  local g root rc=0
  local -A roots=() asks=()
  lock_read
  while IFS= read -r g; do
    if root="$(dead_root "$g")"; then [ "${root#* }" != failed ] || roots[${root% *}]=1
    elif [ -n "$(dead_ask_tag "$g")" ]; then asks[$(fm_get "$g" slug)]=1; fi
  done < <(items_in "$AQ_DIR/queued")
  unlock_read
  for root in "${!roots[@]}"; do ( cmd_settle_after "$root" ) || rc=1; done
  for root in "${!asks[@]}"; do ( settle_dead_ask "$root" ) || rc=1; done
  return "$rc"
}

# settle_dead_ask <slug> [<ask id>] -- a queued item whose ask: hold can never release (ask_dead: cancelled, gone,
# or answered with another option) goes back to its board row with the queued items after it, as a return sends
# them: its row carries that #ask/ gate (return_gates), so the board settles it as any dead ask gate (fleet-dispatch
# settle_answered_gates: posed again, followed to a joined ask, dropped or held). The board row owns a wait on the
# human, not the queue. An item in that chain with no row cannot carry it, so one ask is filed instead (release
# the item off the closed ask, or drop the chain), its id stamped as hold_ask: on the item (not dead_ask:, which
# settle_have reads for a failed after:); its resume runs this again with the id. A slug not queued, or with no
# dead ask, is left alone.
settle_dead_ask() {
  local slug=$1 aid=${2-} have rowless="" stale="" i da err rc=0 why
  local -a chain=() files=()
  mkdir -p "$AQ_DIR" && exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 ||
    { echo "agent-queue: another settle-after holds $AQ_DIR/.settle.lock, so $slug is left to it" >&2; return 0; }
  lock_read
  dead_ask_chain "$slug" || { unlock_read; return 0; }
  have="$(fm_get "${files[0]}" hold_ask)"
  for i in "${!files[@]}"; do [ -n "$(item_row "${files[i]}")" ] || rowless+=" ${chain[i]}"; done
  unlock_read
  [ -z "$aid" ] || [ "$aid" = "$have" ] || return 0
  if [ -n "$have" ]; then
    case "$(ask_pending "$have")" in
      "") SETTLE_RESUME=$aid dead_ask_answer "$slug" "$have"; return ;;
      cancelled* | "no such ask") stale=$have ;;
      *) return 0 ;;
    esac
  fi
  [ -z "$rowless" ] || { dead_ask_post "$slug" "${rowless# } has no board row to carry the gate"; return; }
  exec 9>&-
  err="$(scratch_mktemp)" || { echo "agent-queue: no scratch dir for the return of $slug's chain, so it is left queued" >&2; return 1; }
  ( lock; dead_ask_chain "$slug" || { unlock; exit 0; }
    return_chain "$slug" "its $da hold never releases" "" "" ) 2>"$err" || rc=$?
  why="$(grep -m1 . "$err")"; cat "$err" >&2; rm -f "$err"
  [ "$rc" != 0 ] || return 0
  # A return that refused before closing anything leaves the items queued: ask, or every tick refuses again.
  exec 9>>"$AQ_DIR/.settle.lock" && flock -w "$LOCK_WAIT" 9 || return "$rc"
  lock_read
  dead_ask_chain "$slug" && have="$(fm_get "${files[0]}" hold_ask)" || have=gone
  unlock_read
  # A stamp naming the closed ask this call found is no live ask either.
  [ "$have" = gone ] || [ "${have:-$stale}" != "$stale" ] || dead_ask_post "$slug" "returning them failed: ${why#agent-queue: }" || true
  return "$rc"
}

# dead_ask_chain <slug> -> fills the caller's chain and files arrays with the queued <slug> first and the queued
# items after it (chain_of), and sets da to its ask: tag that can never release (dead_ask_tag); fails when <slug>
# is not queued or has none. The caller holds the lock.
dead_ask_chain() {
  local f s g
  chain=() files=() da=""
  f="$(find_item "$1")"
  [ -n "$f" ] && [ "$(state_of "$f")" = queued ] || return 1
  da="$(dead_ask_tag "$f")"
  [ -n "$da" ] || return 1
  while IFS=$'\t' read -r s g; do chain+=("$s") files+=("$g"); done < <(chain_of "$1" "$f")
}

# dead_ask_post <slug> <why> -- file the one ask for a queued item whose ask: hold is dead and that could not go
# back to its row (<why>): release (take that tag off, so it starts) or drop the chain; recommend release for a
# cancelled or missing ask, drop for one answered with another option.
dead_ask_post() {
  local slug=$1 why=$2 title list n st opts rec ctx q aid da
  local -a chain=() files=()
  lock_read
  dead_ask_chain "$slug" || { unlock_read; return 0; }
  unlock_read
  title="$(fm_get "${files[0]}" title)"; [ -n "$title" ] || title="$(fm_body "${files[0]}" | awk 'NR==1')"
  list="${chain[*]}" n=${#chain[@]}
  st="$(ask_pending "${da#ask:}")"
  opts="release=take $da off $slug, so it starts on the next pass with room"
  [ "$n" = 1 ] || opts+=" and the items after it once it lands"
  opts+="|drop=drop $list from the queue and close their board rows undelivered"
  case "$st" in answered*) rec=drop ;; *) rec=release ;; esac
  ctx="A queue item is one task an agent session works; a board row is that task's line on the board. $slug (${title:0:120}) waits on $da, and that ask is $st, so it never starts$([ "$n" = 1 ] || echo ", nor do the $((n - 1)) queued items after it"). It was not sent back to its board row, where the board would settle the closed ask, because $why."
  q="$slug waits on a closed ask: release it or drop $list?"
  aid="$(settle_post "$slug" "${files[0]}" "$opts" "$rec" "$slug waits on a closed ask for good" "$ctx" "$q")" ||
    { echo "agent-queue: the ask for $slug, held on dead $da, did not post ($aid), so it stays as it is for the next settle-after" >&2; return 1; }
  lock
  if dead_ask_chain "$slug"; then
    fm_set "${files[0]}" hold_ask "$aid"
    item_event item-set "${files[0]}" --why "hold_ask=$aid: $da never releases"
  fi
  unlock
  echo "asked $aid: $slug waits on dead $da ($list)"
}

# dead_ask_answer <slug> <ask id> -- act on the answered ask about a queued item held on a dead ask: release takes
# that ask: tag off the item, drop closes the chain and its rows (cancel_guard reads the ask). An answer that picks
# neither is said on the ask's resume and leaves them.
dead_ask_answer() {
  local slug=$1 aid=$2 pick ans t tags="" da
  local -a chain=() files=()
  exec 9>&-
  settle_pick "$aid" release drop
  case "$pick" in
    release)
      lock
      dead_ask_chain "$slug" || { unlock; return 0; }
      for t in $(fm_get "${files[0]}" tags); do [ "$t" = "$da" ] || tags+="${tags:+ }$t"; done
      # The stamp goes with the tag: left, it would read as answered release for the next dead ask: tag too.
      fm_set "${files[0]}" tags "$tags" hold_ask ""
      item_event item-set "${files[0]}" --why "tags without $da, hold_ask cleared: ask $aid answered release"
      unlock
      echo "released $slug off dead $da (ask $aid)" ;;
    drop)
      ( lock; dead_ask_chain "$slug" || { unlock; exit 0; }
        return_chain "$slug" "its $da hold never releases" "$aid" 1 ) ;;
    *) [ -z "${SETTLE_RESUME-}" ] || echo "agent-queue: ask $aid on $slug, held on dead $da, is answered '${ans:-nothing}', which picks neither release nor drop, so it stays queued: settle it by hand (agent-queue return $slug --why <why>)" >&2 ;;
  esac
}

# cancel_record_only <slug>: an item whose file was deleted outside agent-queue still sits at its
# last step in the chain record (notes log --steps), which fleet-bench counts as chain_drift for
# good. Cancel closes it there, with the project and title of its add; no row is named.
cancel_record_only() {
  local slug=$1 why=${2-} by=${3-} added
  record_active "$slug" || die "nothing active with slug $slug"
  added=$(notes log --days 3650 --item "$slug" --json 2>/dev/null | jq -sc 'map(select(.action == "item-added")) | last // {}')
  chain_event queue item-cancelled "$(jq -r '.from // "-"' <<<"$added")" "$(jq -r '.text // "-"' <<<"$added")" \
    --item "$slug" --to done ${by:+--by "$by"} ${why:+--why "$why"}
  # chain_event reports a refused or failed write on stderr but returns 0, and here the write is the whole cancel
  ! record_active "$slug" || die "$slug is still active in the record: notes ingest record did not close it"
  echo "cancelled $slug in the record: its file was already gone"
}

# record_active <slug> -> 0 when the chain replay holds <slug> short of done. A replay that fails (no stage
# registry) dies here, so a cancel never reads "not active" from an empty read.
record_active() {
  local steps
  steps=$(notes log --steps --json) || die "notes log --steps failed, so the record cannot say whether $1 is active"
  jq -e --arg s "$1" 'any(.steps[]? | select(.step != "done"); (.items // []) | index($s))' >/dev/null <<<"$steps"
}

# cancel_who -> who a cancel is attributed to: the Claude session, else the item the caller works,
# else nothing (a terminal). A caller with an identity owes a reason; the human at a terminal does not.
cancel_who() { printf '%s' "${CLAUDE_CODE_SESSION_ID:-${AGENT_QUEUE_ITEM:-}}"; }

# cancel_check <why> [<as>] -> die when a session or script cancels with no reason, or a cancel --as has none to drop its row with.
cancel_check() {
  case "$1" in *$'\n'*) die "--why is one line" ;; esac
  [ -z "${2:-}" ] || [ -n "$1" ] || die "--as $2 drops the item's board row with its --why: give --why \"<what did it, or what it duplicates>\""
  [ -n "$1" ] || [ -z "$(cancel_who)" ] || die "a cancel from a session or script needs --why \"<reason>\": who cancelled it and why stay on the item"
}

# cancel_row_check <file> <as> <human words> -> die when a session or script cancels an item with a board row and
# says nothing that ends the row: no --as, and no --ask or --quote (the human's words, which fleet-dispatch reap
# also drops the row on, cancel_drop). Reap reads such a cancel as a failed run, un-starts the row and the next
# fill starts it again while the work is moot or owned elsewhere (ar-8161: validate items cancelled for a moved
# head, owned-by and moot cancels, re-promoted 11-28 to 12-05). The human at a terminal or the Queue tab is not held.
cancel_row_check() {
  local row
  [ -z "$2$3" ] && [ -n "$(cancel_who)" ] || return 0
  row="$(item_row "$1")"; [ -n "$row" ] || return 0
  die "$(fm_get "$1" slug) works board row $row, and a plain cancel hands that row back to run again: --as done|duplicate|moot --why \"<what did it, what it duplicates, or why it is no longer needed>\" drops the row; to hand it back behind what holds it, agent-queue return $(fm_get "$1" slug) --why \"<why>\" --gate <tag> (owned by another item: --gate after/<that item's row id>)"
}

# The cancel_guard matchers are store ops (fleet src/queue/cancel.rs), the same engine the greps were:
# ask_offers_cancel <id> -> whether the ask offers a cancel or drop option, the only answer that takes the
# human's work off the queue (cancel_guard, human-work); ask_names <ask file> <slug> -> whether the ask names
# the item's whole slug (grep -w took fix-ci from an ask about fix-ci-2, ar-2717); cancel_answer, cancel_word
# and cancel_not read their one argument (an answer is cancel or drop; a quote says cancel or drop; a quote
# says not, don't, never or keep).
ask_offers_cancel() { aq_store ask-offers-cancel "$1" --asks "$AQ_ASKS" || store_rc $?; }
ask_names() { aq_store ask-names "$2" --file "$1" || store_rc $?; }
cancel_answer() { aq_store cancel-answer <<<"$1" || store_rc $?; }
cancel_word() { aq_store cancel-word <<<"$1" || store_rc $?; }
cancel_not() { aq_store cancel-not <<<"$1" || store_rc $?; }

# cancel_pr_guard <file> -> die when a session or script cancels an item that lists a PR still open which no other
# live item owns: nothing reads a closed item's PRs again, so the PR is stranded (ar-9849: private #302 and #453,
# bnb-game-servers#67 and tilecast#47 sat so). Not landed is each open_pr: ref, and each pr: ref while merged: is
# empty (agent-land empties it while any of them is open). A PR merged or closed passes, and so does one another live
# item lists (live_owner pr), as the PR was handed to it; one its forge cannot read holds, since it may be open. A
# validate item lists the PR it reviews and owns none, so it is not held. Under the writer's lock, as every caller
# holds it; the state is read now (a MERGED one stays cached), as the retry after closing or landing the PR must see
# it, and only an item with such a PR asks. The human at a terminal or the Queue tab is not held, as in cancel_guard.
cancel_pr_guard() {
  local slug refs ref st own
  [ -n "$(cancel_who)" ] || return 0
  [[ " $(fm_get "$1" tags) " != *" validate "* ]] || return 0
  slug="$(fm_get "$1" slug)"
  refs="$(fm_get "$1" open_pr)"
  [ -n "$(fm_get "$1" merged)" ] || refs+=" $(fm_get "$1" pr)"
  for ref in $(tr ' ' '\n' <<<"$refs" | grep -E '^[^/[:space:]]+/[^#[:space:]]+#[0-9]+$' | sort -uf); do
    st="$(pr_state "$ref" now || true)"
    case "$st" in MERGED | CLOSED) continue ;; esac
    own="$(live_owner pr "$ref" "$slug")" || die "$slug: could not check the queue for another item owning PR $ref"
    [ -z "$own" ] || continue
    # gate: aq-cancel-guard
    die "$slug lists PR $ref, ${st:-unreadable} here, and no other live item owns it, so closing $slug strands it: land it (agent-land ${ref##*#} --item $slug), close it (gh pr close ${ref##*#} -R ${ref%#*}) and cancel again, hand it to the live item that takes it over (agent-queue set <that item> open_pr=$ref, its PR body naming that item), or move $slug to review until it merges (fleet-dispatch reap closes it then)"
  done
}

# cancel_guard <file> <ask> -> die when a session or script cancels work the human asked for (human_work)
# without an answered ask that names the item: an answer about other work is not one about this. Any
# --ask is checked so, since the item records it as the decision. The judge never gives such an ask a
# cancel or drop: agent-ask reads `human-work --answer` and holds that answer for the human (ar-5962). A judge answer stays
# accepted (ar-4765), since an ask answered before that is a ruling already given; a session's or
# shepherd's own answer is no ruling, so only the judge's or the human's counts. The human at
# a terminal or the Queue tab's button is not held. 2026-11-12: two cleanups cancelled 220 from: human
# items, one by looping a dead chain.
cancel_guard() {
  local slug pend f by ans names
  cancel_pr_guard "$1"
  slug="$(fm_get "$1" slug)"
  if [ -n "$2" ]; then
    [[ "$2" =~ ^[A-Za-z0-9_-]+$ ]] || die "--ask takes an ask id, not $2"
    f="$(compgen -G "$AQ_ASKS/*/$2.md" | awk 'NR == 1')"
    [ -n "$f" ] || die "$slug: ask $2: no such ask"
    # Only an answer of cancel or drop authorizes it, never one the caller names: when any answer did,
    # "keep" cancelled the item (ar-2717). The ask offers one of them, so a free-text ask authorizes nothing.
    ask_offers_cancel "$2" \
      || die "$slug: ask $2 offers no cancel or drop option: post one with them (agent-ask post --options 'drop|keep')"
    pend="$(ask_pending "$2")"
    # gate: aq-cancel-guard
    [ -z "$pend" ] || die "$slug: ask $2 is $pend: --ask names an ask answered cancel or drop"
    ans="$(sed -n '/^answer: /{s///p;q;}' "$f")"; ans="${ans%% *}"; ans="${ans%[.,;:!]}"; ans="${ans,,}"
    if ! cancel_answer "$ans"; then
      # A worded answer counts when agent-ask reads exactly one option in it, and that one cancels.
      names="$(AGENT_ASK_ROOT="$AQ_ASKS" "$AQ_ASK" answer-names "$2" 2>/dev/null | tr '[:upper:]' '[:lower:]')"
      cancel_answer "$names" && [ "$(grep -c . <<<"$names")" = 1 ] \
        || die "$slug: ask $2 is answered ${ans:-nothing}, not cancel or drop: --ask names an ask answered cancel or drop"
    fi
    # An empty by is legacy (before answered_by), when every answer was the human's. Kept 2026-12-05
    # (ar-7712): 171 answered asks from 2026-10-30 to 11-03 still lack the field; drop '' once
    # agent-ask writes answered_by: human into them.
    by="$(sed -n '/^answered_by: */{s///p;q;}' "$f")"
    case "$by" in '' | human | judge) ;; *) die "$slug: ask $2 is answered by $by: --ask names an ask the judge or the human answered" ;; esac
    # gate: aq-cancel-guard
    ask_names "$f" "$slug" || die "$slug: ask $2 does not name $slug: --ask names the answer about this item"
    return 0
  fi
  # gate: aq-cancel-guard
  [ -n "$(cancel_who)" ] || return 0
  human_work "$(fm_get "$1" from)" "$(fm_get "$1" tags)" || return 0
  # --quote, checked by quote_check before the lock: the human's own words are the decision. One quote
  # cancels one item (quote_claim), so a loop cannot spend one "cancel" on every item the human asked for.
  if [ -n "${3:-}" ]; then quote_claim "$slug" "$3"; return 0; fi
  die "$slug is work the human asked for: a session or script cancels it only with --ask <id>, an ask naming it that the human or the judge answered cancel or drop (agent-ask post --options 'drop|keep'), drop --dup-of <live twin> or --done-by <merged PR> --why <what is the same> when it is a duplicate or already done (no ask), cancel --quote '<the human's words>' that say cancel in this session, or the human cancels it from a terminal or the Queue tab"
}

# quote_check <slug> <quote> -> die unless the quote is the human's words asking for a cancel: two words or
# more, a cancel word (cancel_word, misspellings included), no not, don't, never or keep, and agent-ask
# said finds them typed in this attended session in the last hour. Its proof is the words, not their
# meaning: which item they are about is the session's reading, as it is for agent-ask answer --quote.
# 2026-12-05: the human said "cancel it now" three times and each needed an ask posted first that
# named the full slug (ar-7651).
quote_check() {
  local said
  [ "$(wc -w <<<"$2")" -ge 2 ] || die "$1: --quote '$2' is one word: quote the human's sentence that asks for the cancel"
  cancel_word "$2" || die "$1: --quote '$2' does not say cancel or drop: quote the human's words that ask for it"
  ! cancel_not "$2" || die "$1: --quote '$2' says not, don't, never or keep: that is no ask to cancel"
  said="$("$AQ_ASK" said --since "@$(( $(date +%s) - AQ_HUMAN_QUOTE_SECS ))" "$2" 2>&1)" \
    || die "$1: --quote is not the human's words in this session in the last hour: ${said:-agent-ask said failed}"
}

# quote_claim <slug> <quote> -> die when this session's quote already cancelled another item; else record it
# in $AQ_DIR/quote-cancels.tsv (session, quote, slug). The caller holds the lock.
quote_claim() {
  local led="$AQ_DIR/quote-cancels.tsv" who used
  who="$(cancel_who)"
  used="$(awk -F'\t' -v w="$who" -v q="$2" -v s="$1" '$1 == w && $2 == q && $3 != s { print $3; exit }' "$led" 2>/dev/null)"
  [ -z "$used" ] || die "$1: --quote '$2' already cancelled $used: one quote cancels one item, so quote the words that name this one"
  printf '%s\t%s\t%s\n' "$who" "$2" "$1" >> "$led"
}

# cancel_why <why> <ask> [quote] -> the reason with the ask or the human's words that settled it, one space
# between parts, so the item names the decision.
cancel_why() {
  local parts=()
  [ -z "$1" ] || parts+=("$1")
  [ -z "$2" ] || parts+=("(ask $2)")
  [ -z "${3:-}" ] || parts+=("(the human: '$3')")
  printf '%s' "${parts[*]}"
}

# cancel_stamp <file> <why> [<as>] -> cancelled_by:, cancel_why: and cancel_as: on the item, the one record of a cancel.
cancel_stamp() {
  local who; who="$(cancel_who)"
  [ -z "$who" ] || fm_set "$1" cancelled_by "$who"
  [ -z "$2" ] || fm_set "$1" cancel_why "$2"
  [ -z "${3:-}" ] || fm_set "$1" cancel_as "$3"
}

# cancel_opt <flag> <value> -- one of cancel's options into the caller's why, ask or as (cmd_cancel, cmd_move).
# --as says the work needs no run: done (other work did it), duplicate (another item or row is the same
# work) or moot (nothing needs doing any more: obsolete, superseded, overtaken by a change). fleet-dispatch reap drops the row of such a cancel with its cancel_why instead of handing it back
# (cancel_drop), so a session's duplicate never sits open on the board (ar-7884).
cancel_opt() {
  case "$1" in
    --why) why="${2:?--why needs a reason}" ;;
    --ask) ask="${2:?--ask needs an ask id}" ;;
    --as) as="${2:?--as needs done, duplicate or moot}"
      case "$as" in done | duplicate | moot) ;; *) die "--as is done, duplicate or moot, not $as" ;; esac ;;
  esac
}

# row_last_done <board>:<key> -> the newest done item naming the row (`row:`, or `from: board:`, as
# item_row reads it), as latest_done orders a slug's.
row_last_done() { aq_store row-last-done --row "$1" || store_rc $? || return 0; }
