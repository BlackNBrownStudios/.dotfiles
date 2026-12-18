# shellcheck shell=bash
# agent-queue lib/set.sh: set, bump, rehome, retask, comment, attribute, credit-of and grant-names (and the client guard on project=): editing an open item's fields, owners, priority, project and row.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

cmd_bump() {
  local slug="${1:?usage: agent-queue bump <slug> <priority>}" prio="${2:?usage: agent-queue bump <slug> <priority>}" f
  prio_rank "$prio" >/dev/null || die "priority is $PRIO_LIST, not $prio"
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  fm_set "$f" priority "$prio"
  item_event item-set "$f" --why "priority=$prio"
  echo "$slug -> $prio"
  # The row is where the order reads it (row_prios); notes writes it, so the lock goes first.
  unlock
  row_prio_write "$f" "$prio"
  # Priority never overrides an after: (a dependency claim), so an urgent item it holds says so.
  local after hold
  after="$(fm_get "$f" after)"
  [ "$prio" = urgent ] && [ -n "$after" ] && [[ "$f" == */queued/* ]] || return 0
  hold="$(hold_reason "$f")"
  case "$hold" in
    "after "*" closed "*) echo "agent-queue: $slug is held $hold" >&2 ;;
    "after "*" "*) echo "agent-queue: $slug is held $hold: it starts when those land; agent-queue set $slug after= runs it now" >&2 ;;
    "after "*) echo "agent-queue: $slug is held $hold: it starts when that lands; agent-queue set $slug after= runs it now" >&2 ;;
  esac
}

# place_step_target <slug> (--up | --down) -> the slug to drop it after, or @first, @stay (already at the end) or @red
# (a red keeps its own place). The slugs a red does not head, in queue order: a step never passes a red.
place_step_target() {
  local snap
  snap="$(collect queued)" || die "could not read the queue"
  jq -e --arg s "$1" 'any(.[]; .slug == $s)' <<<"$snap" >/dev/null || die "nothing queued with slug $1"
  jq -r --arg x "$1" --arg m "$2" '
    [.[] | select(((.tags // "") | if type == "array" then join(" ") else tostring end | [splits("\\s+")] | index(["red"])) == null) | .slug] as $o
    | ($o | index($x)) as $i
    | if $i == null then "@red"
      elif $m == "--up" then (if $i == 0 then "@stay" elif $i == 1 then "@first" else $o[$i - 2] end)
      else (if $i == ($o | length) - 1 then "@stay" else $o[$i + 1] end) end' <<<"$snap" || die "could not work out the place"
}

# place <slug> (--after <slug> | --first | --up | --down | --clear): the human's place in the queue, a `pos:` number on a queued item.
# ORDER sorts every placed item first, after the reds only, by pos, so a place beats urgent and the computed order of
# the rest follows. A placed item sorts before every unplaced one, so a drop after an unplaced row pins each queued
# item up to that row too (a red keeps its own first place and is never pinned): the table then reads as dropped.
# pos is renumbered 1..n over the placed items, only the ones whose number changes are written. --first puts the item
# ahead of every placed one; --clear drops its place. --up and --down move the item one step in the queue order, over the
# items a red does not head (--up at the head and --down at the tail change nothing; ar-8544). fleet-dispatch's pass_order
# starts placed items in pos order, ahead of urgent, chain and short items (queue.sh). The order is read before the lock
# (it asks notes), the writes take it, and an item that left queued in between is skipped. A start and a return to queued delete the pos
# (move.sh), and ORDER reads it on a queued item only. A red item keeps the place the reds give it: it takes none.
cmd_place() {
  local usage="usage: agent-queue place <slug> (--after <slug> | --first | --up | --down | --clear)" slug="${1:?$usage}" mode="${2:-}" target="${3:-}"
  local f snap plan s p
  case "$mode" in
    --up | --down)
      [ -z "$target" ] || die "$mode takes no slug: $usage"
      target="$(place_step_target "$slug" "$mode")" || exit 1
      case "$target" in
        @red) die "$slug is red: a red item keeps its own place" ;;
        @stay) echo "$slug -> already at the $([ "$mode" = --up ] && echo head || echo tail) of the order"; return 0 ;;
        @first) mode=--first target='' ;;
        *) mode=--after ;;
      esac ;;
  esac
  case "$mode" in
    --after) [ -n "$target" ] && [ "$target" != "$slug" ] || die "--after needs another queued item's slug: $usage" ;;
    --first | --clear) [ -z "$target" ] || die "$mode takes no slug: $usage" ;;
    *) die "$usage" ;;
  esac
  if [ "$mode" = --clear ]; then
    lock
    f="$(find_item "$slug")"; [[ "$f" == */queued/* ]] || die "nothing queued with slug $slug"
    if [ -n "$(fm_get "$f" pos)" ]; then
      header_del "$f" pos
      item_event item-set "$f" --why "pos cleared"
    fi
    echo "$slug -> no place"
    return 0
  fi
  snap="$(collect queued)" || die "could not read the queue"
  jq -e --arg s "$slug" 'any(.[]; .slug == $s)' <<<"$snap" >/dev/null || die "nothing queued with slug $slug"
  jq -e --arg s "$slug" 'any(.[]; .slug == $s and ((.tags // "") | if type == "array" then join(" ") else tostring end | [splits("\\s+")] | index(["red"])) == null)' <<<"$snap" >/dev/null || die "$slug is red: a red item keeps its own place"
  [ "$mode" = --first ] || jq -e --arg s "$target" 'any(.[]; .slug == $s)' <<<"$snap" >/dev/null || die "nothing queued with slug $target"
  plan="$(jq -r --arg x "$slug" --arg a "$target" '
    def red: ((.tags // "") | if type == "array" then join(" ") else tostring end | [splits("\\s+")] | index(["red"])) != null;
    def placed: ((.pos // "") | tostring | test("^[0-9]+$"));
    def num: if placed then (.pos | tonumber) else 0 end;
    . as $all | [.[] | select(.slug != $x)] as $rest
    | (if $a == "" then -1 else ($rest | map(.slug) | index($a)) end) as $i
    | [$rest | to_entries[] | select((.value | red | not) and ((.value | placed) or .key <= $i))] as $keep
    | ($keep | map(select(.key <= $i)) | length) as $k
    | ([$keep[:$k][].value.slug] + [$x] + [$keep[$k:][].value.slug]) as $order
    | ($all | map({(.slug): num}) | add) as $cur
    | $order | to_entries[] | select(.value as $sl | $cur[$sl] != (.key + 1)) | "\(.value) \(.key + 1)"' <<<"$snap")" || die "could not work out the place"
  lock
  while read -r s p; do
    [ -n "$s" ] || continue
    f="$(find_item "$s")" || f=""
    if [[ "$f" != */queued/* ]]; then [ "$s" != "$slug" ] || die "$slug left the queued state"; continue; fi
    fm_set "$f" pos "$p"
    item_event item-set "$f" --why "pos=$p"
  done <<<"$plan"
  echo "$slug -> place $(fm_get "$(find_item "$slug")" pos)"
}

# check_set_enum <key> <value> <slug>: the fields whose value is one of a few words or a sha, and a pr= or open_pr= a queue item's
# session adds (check_pr_claim, before cmd_set's lock since it reads the forge); any other key passes.
check_set_enum() {
  case "$1" in
    pr | open_pr) check_pr_claim "$3" "$(pr_list "$2")"; [ -n "${AGENT_QUEUE_ITEM:-}" ] || check_pr_known "$(pr_list "$2")" "$3" ;;
    # review_fix: what a trainee's batch review changed before it landed the diff, read by fleet-bench's Trainee table.
    review_fix) [[ "$2" =~ ^(none|small)?$ ]] || die "review_fix is none or small, not $2" ;;
    # verdict, verdict_head: a validate item's review of its PR, set by agent-land --verdict beside the `review` status the gate reads.
    verdict) [[ "$2" =~ ^(pass|fail)?$ ]] || die "verdict is pass or fail, not $2" ;;
    verdict_head) [[ "$2" =~ ^([0-9a-f]{7,40})?$ ]] || die "verdict_head is the commit sha the verdict reviewed, not $2" ;;
    # owner: a board item's row owner (ar-7683), which fleet-dispatch and agent-land read as agent work or the human's.
    owner) [[ "$2" =~ ^(agent|human)?$ ]] || die "owner is agent or human, not $2" ;;
    effort) [[ "$2" =~ ^[a-z]*$ ]] || die "effort is a word such as medium or high, not $2" ;;
    # overlaps: the live item whose row this one's is like (add_overlap), which dispatch skips it behind; empty clears it.
    overlaps) [[ "$2" =~ ^([a-z0-9][a-z0-9.-]*)?$ ]] || die "overlaps is one item slug, or empty to clear it, not $2" ;;
  esac
}

# set_after_check <slug> <--file or empty> <after value> <key=value>... -- cmd_set's check of an after=: each slug
# known and not the item (check_after), and never empty on a validate item, which reviews its after: author's PR:
# cleared, it validates nothing and every start refuses it (ar-10087). Its tags are a tags= in the same set, else the
# active item's; a --file record is done and starts nothing.
set_after_check() {
  local slug=$1 file=$2 after a tags=''; after="$(word_list "$3")"; shift 3
  check_after "$after" "$slug"
  [ -z "$file" ] && [ -z "$after" ] || return 0
  for a in "$@"; do case "$a" in tags=*) tags=" ${a#tags=} " ;; esac; done
  [ -n "$tags" ] || tags=" $(fm_get "$(find_item "$slug")" tags 2>/dev/null) "
  [[ "$tags" != *" validate "* ]] ||
    die "$slug is a validate item: after= leaves it no author to review, so no start would take it; cancel it instead (agent-queue cancel $slug --why \"<its author closed, or its PR landed>\")"
}

# cmd_set <slug> [--file <done item file>] <key=value>... -- --file names one finished item of the slug by its file
# (set_item): a slug reaches only its active item or its newest finished one, so an older run of a reused slug could
# never take its own end_reason (ar-8502).
cmd_set() {
  local slug="${1:?usage: agent-queue set <slug> [--file <done item file>] <key=value>...}" f kv k takes_set="" old_takes="" file=""
  shift; [ "${1:-}" != --file ] || { file="${2:?usage: agent-queue set <slug> --file <done item file> <key=value>...}"; shift 2; set_file_keys "$@"; }
  [ $# -gt 0 ] || die "usage: agent-queue set <slug> [--file <done item file>] <key=value>..."
  for kv in "$@"; do
    k="${kv%%=*}"
    [ "$k" != "$kv" ] || die "not key=value: $kv"
    case "$SETTABLE" in *" $k "*) ;; *) die "not a settable field: $k" ;; esac
    [ "$k" != tags ] || OWN_PR_SET="$(pr_list "$(for a in "$@"; do case "$a" in pr=* | open_pr=*) printf '%s ' "${a#*=}" ;; esac; done)")" check_tags "${kv#*=}" "$slug"
    # takes: the rows it names, resolved to <board>:<id> before the lock (notes reads the board); empty clears it.
    [ "$k" != takes ] || [ -z "${kv#*=}" ] || takes_set="$(takes_resolve "${kv#*=}" | paste -sd" ")" || exit 1
    [ "$k" != run ] || [ -z "${kv#*=}" ] || job_check "${kv#*=}" ""
    [ "$k" != priority ] || prio_rank "${kv#*=}" >/dev/null || die "priority is $PRIO_LIST, not ${kv#*=}"
    [ "$k" != after ] || set_after_check "$slug" "$file" "${kv#*=}" "$@"
    # phases: the plan checklist numbers the item holds, as add --plan writes them (ar-2905).
    [ "$k" != phases ] || [[ "$(word_list "${kv#*=}")" =~ ^([0-9]+( [0-9]+)*)?$ ]] || die "phases is plan checklist numbers such as 3 4, not ${kv#*=}"
    # merged: the merge commit of each PR in pr:, in step; a PR ref here (fix-ci-ghw, 2026-11-13) failed merge proof every reap.
    [ "$k" != merged ] || [[ "$(word_list "${kv#*=}")" =~ ^([0-9a-f]+( [0-9a-f]+)*)?$ ]] || die "merged is the merge commit sha of each PR in pr:, not ${kv#*=}"
    # landed_by: "<session id>=<owner>/<repo>#<N>" per PR a session landed, read by the nightly outcomes pass (ar-2779).
    [ "$k" != landed_by ] || [[ "$(word_list "${kv#*=}")" =~ ^($LANDED_PAIR(\ $LANDED_PAIR)*)?$ ]] || die "landed_by is <session id>=<owner>/<repo>#<N> per PR, not ${kv#*=}"
    [ "$k" != end_reason ] || [ -z "${kv#*=}" ] || check_end "${kv#*=}"
    check_set_enum "$k" "${kv#*=}" "$slug"
    # proves_at: when a red fix's probe can first read it (the next run of a CronJob), read by fleet-triage triage (cause_tries).
    # The round trip refuses a time of the right shape that is no date (2026-11-31), which triage would read as none.
    [ "$k" != proves_at ] || [ -z "${kv#*=}" ] || [ "$(date -u -d "${kv#*=}" +%FT%TZ 2>/dev/null)" = "${kv#*=}" ] || die "proves_at is a UTC time such as 2026-11-22T12:00:00Z, not ${kv#*=}"
    if [ "$k" = project ] && [ "$(project_resolve "${kv#*=}")" != "${kv#*=}" ]; then
      die "unknown project: ${kv#*=} (not a canonical project in $AQ_MAP)"
    fi
  done
  lock
  f="$(set_item "$slug" "$file")" || exit 1
  [[ "$f" == "$AQ_DIR"/done/* ]] || set_owners "$slug" "$f" "$@"
  # The row it works before the set, with the profile and owner that row is on (item_row).
  local left_row="" left_prof="" left_owner="" set_kv=()
  case " $* " in *" row="* | *" from="*)
    left_row="$(item_row "$f")" left_prof="$(fm_get "$f" profile)" left_owner="$(fm_get "$f" owner)" ;;
  esac
  # merged: is the merge of each PR in pr:, so a new pr: drops an old merged: unless this set names
  # one too (agent-land sets both), or done ok would pass on the last PR's merge (cmd_move). A done ok
  # item has passed that check, so its merged: is the proof it shipped: a pr: fixed or cleared after
  # the PR record is gone keeps it, unless the new pr: lists a different number of PRs, which would
  # put the lists out of step for reopen --unland (ar-3899, seen 2026-11-19 on the audio items).
  # Keys are matched per argument: a title= or note= value holding " merged=" names no merged:.
  local new_pr="" set_pr="" set_merged=""
  for kv in "$@"; do
    case "${kv%%=*}" in pr) set_pr=1 new_pr="$(pr_list "${kv#*=}")" ;; merged) set_merged=1 ;; esac
  done
  if [ -n "$set_pr" ] && [ -z "$set_merged" ] && [ "$new_pr" != "$(fm_get "$f" pr)" ]; then
    local -a new_refs old_oids
    read -ra new_refs <<<"$new_pr"
    read -ra old_oids <<<"$(fm_get "$f" merged)"
    [ "$(state_of "$f")" = done ] && [ "$(fm_get "$f" status)" = ok ] &&
      { [ "${#new_refs[@]}" -eq 0 ] || [ "${#new_refs[@]}" -eq "${#old_oids[@]}" ]; } ||
      header_del "$f" merged
  fi
  old_takes="$(item_takes "$f" | paste -sd' ')"
  for kv in "$@"; do
    case "$kv" in
      takes=*) kv="takes=$takes_set" ;;
      session=*) kv="session=$(qualified "${kv#*=}")" || exit 1 ;;
      after=*) kv="after=$(word_list "${kv#*=}")"; [ -z "$(fm_get "$f" phase_keys)" ] || fm_set "$f" after_by_hand yes ;;
      # pr: is a space list, as agent-land and reap split it: a comma list read as one ref, and agent-land
      # failed all five PRs of release-lane-reserve 'no merge recorded' (2026-11-09, ar-1228).
      pr=* | open_pr=*) kv="${kv%%=*}=$(pr_list "${kv#*=}")" ;;
      # a number set by hand wins: the keys add --plan wrote would move it back (phases_resolve)
      phases=*) kv="phases=$(word_list "${kv#*=}")"; header_del "$f" phase_keys ;;
      title=*) kv="title=$(oneline "${kv#*=}")" ;;
    esac
    fm_set "$f" "${kv%%=*}" "${kv#*=}"
    set_kv+=("$kv")
  done
  [ "$(state_of "$f")" != done ] || stamp_outcome "$f"
  item_event item-set "$f" --why "${set_kv[*]}"
  # The item is written: the row writes below are notes', which waits on its ptask.lock with no bound (cmd_move, ar-3025). Unlocked, the item may move on, so they read it where it is now.
  local cur
  if [ -z "${AQ_LOCKED-}" ]; then unlock; [ -n "$file" ] || { cur="$(find_item "$slug" any)" && f="$cur"; }; fi
  echo "$slug: $*"
  # priority= goes on the row too, as bump writes it: the order reads the row (row_prios).
  for kv in "$@"; do
    [ "${kv%%=*}" = priority ] && [ "$(state_of "$f")" != done ] || continue
    row_prio_write "$f" "${kv#*=}"
  done
  [ -z "$left_row" ] || [ "$left_row" = "$(item_row "$f")" ] || repoint_row "$slug" "$f" "$left_row" "$left_prof" "$left_owner"
  case " $* " in *" takes="*) [ "$(state_of "$f")" = done ] || repoint_takes "$slug" "$f" "$old_takes" ;; esac
}

# check_pr_claim <slug> <pr list> -- pr: lists the PRs an item opened or whose body names it, never one that only waits
# on it. A queue item's session ($AGENT_QUEUE_ITEM set, the item's own or another's) adds a PR to pr: or open_pr: only when its
# body has the line "Item: <slug>" or "Task: <the item's row id>" (trailing blanks aside); a ref the item lists in either passes, so trimming its list is never
# refused. agent-land and fleet-dispatch prove their own ties (own_item, the item's branch, plan ticks) and pass
# AQ_PR_PROVEN=1. Why: ten sessions whose PRs waited on ucp-3913's red appended them to its pr: by hand (2026-12-01/02,
# then fix-ci's "claim" rule), pr_twin_owner made it the owner of each, and its wind-down cleared them by hand (bk-306).
# The own session too: ar-8864's found its work merged by ar-8855's PR, set pr= to it with a repo that does not exist,
# then merged= and done ok, so reap could prove no merge and its row sat started for days (ar-5747). Work another
# item's merged PR did is agent-queue drop --done-by.
check_pr_claim() {
  local slug=$1 me=${AGENT_QUEUE_ITEM:-} f old row ref body drop=
  [ -n "$me" ] && [ -z "${AQ_PR_PROVEN:-}" ] || return 0
  [ "$me" != "$slug" ] || drop=". Another item's merged PR that did this work: agent-queue drop $slug --done-by <its ref> --why \"<what it did>\""
  f="$(find_item "$slug" any)"
  [ -n "$f" ] || return 0
  old=" $(fm_get "$f" pr) $(fm_get "$f" open_pr) " row="$(item_row "$f")"
  row=${row##*:}
  for ref in $2; do
    [[ "${old,,}" != *" ${ref,,} "* ]] || continue
    [[ "$ref" == */*#* ]] || die "pr=$ref: $me cannot add a PR to $slug without its <owner>/<repo>, so its body cannot be read"
    body="$(so_pr_view "$ref" "$(so_pr_dir "$ref" "$(fm_get "$f" project)")" body .body 2>/dev/null)" ||
      die "pr=$ref: $me adds a PR to $slug, and its body could not be read to find an \"Item: $slug\" line; check the <owner>/<repo> (gh repo view) and retry, or land it with agent-land --item $slug$drop"
    grep -qxF -e "Item: $slug" ${row:+-e "Task: $row"} <<<"$(tr -d '\r' <<<"$body" | sed 's/[[:space:]]*$//')" && continue
    [ "$me" != "$slug" ] ||
      die "pr=$ref: its body has no \"Item: $slug\"${row:+ or \"Task: $row\"} line, so it is not $slug's work. Your own PR: add the line to its body, then set it again. Another item's merged PR that did this work: agent-queue drop $slug --done-by $ref --why \"<what it did>\""
    die "pr=$ref: its body has no \"Item: $slug\"${row:+ or \"Task: $row\"} line, so it is not $slug's work. A PR that waits on $slug stays on its own item: queue its landing with agent-queue add --after $slug"
  done
}

# check_pr_known <pr list> [slug] -- a pr: written outside a queue item's session (set pr= with $AGENT_QUEUE_ITEM unset,
# and add --pr) names a PR its forge knows; inside one, check_pr_claim's body read already fails on it (ar-5747). A ref whose
# repo name has a checkout here (so_pr_dir), or one the item already lists, passes with no read: close_row proves by that
# name, and GitHub redirects a moved owner. Any other is read once, and one gh says does not exist (so_pr_view rc 3; a
# Forgejo 404 reads as a failed read there) is refused: no merge proof can find it, so close_row holds its row on
# reap_stuck for DISPATCH_ORPHAN_HOURS. A failed read passes, since a forge that did not answer proves nothing.
# agent-land and fleet-dispatch prove their own refs (AQ_PR_PROVEN). Why: a session recorded ar-8864's pr: as
# kblack0610/dotfiles#5473 (the repo is BlackNBrownStudios/.dotfiles), and its row read as open work for 2h22m, the
# chain KPI merged_open_rows red (2026-12-11, ar-6521); ar-77's kblack0610/dotfiles#802 was the same (ar-4702).
check_pr_known() {
  local ref old="" f rc
  [ -z "${AQ_PR_PROVEN:-}" ] || return 0
  [ -z "${2-}" ] || ! f="$(find_item "$2" any)" || [ -z "$f" ] || old=" $(fm_get "$f" pr) $(fm_get "$f" open_pr) "
  for ref in $1; do
    [[ "$ref" == */*#* ]] && [[ "${old,,}" != *" ${ref,,} "* ]] && [ -z "$(so_pr_dir "$ref")" ] || continue
    rc=0; so_pr_view "$ref" "" number .number >/dev/null 2>&1 || rc=$?
    [ "$rc" != 3 ] || die "pr=$ref: gh says there is no such PR or repo (or this token cannot see it), so no merge proof can find it and the item's row stays open; record the <owner>/<repo>#<N> of the PR's URL (gh pr view <N> -R <owner>/<repo> --json url)"
  done
}

# takes_owner <ids> <self slug> -- refused when another live item already works or takes one of the rows
# (<board>:<id>, as takes_resolve gives them).
takes_owner() {
  local t own
  for t in $1; do
    own="$(live_owner row "$t" "$2")"
    own="${own%%$'\t'*}"
    [ -z "$own" ] || die "takes ${t#*:}: $own already works that row; to take it over: agent-queue claim $own"
  done
}

# repoint_takes <slug> <file> <old takes> -- a `set takes=` marks each row the item newly takes as a move to its
# state would mark it (mark_takes's verb), and un-starts each it no longer takes (unstart_takes: not one another
# live item holds). Warns, never fails: the item is the state.
repoint_takes() {
  local t new add=() gone=()
  new="$(item_takes "$2" | paste -sd' ')"
  for t in $new; do [[ " $3 " == *" $t "* ]] || add+=("$t"); done
  for t in $3; do [[ " $new " == *" $t "* ]] || gone+=("$t"); done
  case "$(state_of "$2")" in queued) takes_do start ${add[@]+"${add[@]}"} ;; *) takes_do run ${add[@]+"${add[@]}"} ;; esac
  [ "${#gone[@]}" -eq 0 ] || unstart_takes "${gone[@]}" || true
}

# set_owners <slug> <item file> <key=value>...: the owner checks of a set on a live item (live_owner): a
# tags= with a cause: another item owns, a plan= or phases= that puts it on a phase another item holds. A claim
# by set is how a session that takes on a phase's scope says so, so a second session finds it taken. A pr= or
# open_pr= is never refused here for another item listing the PR: agent-land and reap record the PR an item opened
# or merged, a fact about the PR (a refusal there failed agent-land's record step); check_pr_claim, before the lock,
# refuses only a PR a queue item's session adds whose body does not name the item. Under the lock.
set_owners() {
  local slug="$1" f="$2" kv plan ph
  shift 2
  plan="$(fm_get "$f" plan)" ph="$(fm_get "$f" phases)"
  for kv in "$@"; do
    case "${kv%%=*}" in
      tags) cause_owner "${kv#*=}" "$slug" ;;
      takes) takes_owner "$takes_set" "$slug" ;;
      plan) plan="${kv#*=}" ;;
      phases) ph="$(word_list "${kv#*=}")" ;;
    esac
  done
  case " $* " in *" plan="* | *" phases="*) plan_phase_owner "$slug" "$plan" $ph ;; esac
}

# link <slug> <board>:<id> [profile=<p>] [owner=<o>] [--free] -- give an item with no board row the row filed for
# it or named for it (inbox-triage, when a line from the outbox lands, ar-7103; agent-land, the row its PR body's
# Task: line names), and mark that row by the item's state as a move to it would: started for a queued item,
# running for an active one (mark_row), closed for one done ok (close_row_on_item, a PR's item too: done ok with
# a PR means merged, cmd_move, and its landing found no row to close). Marked, the row reads taken: one an item
# works but left open read free, and a promote queued a second item on it (ucp-3386 beside #3553, ar-6521). A
# failed or dropped item's row stands. An item that already has a row is refused: that row is the item's, and
# `set row=` is how it moves. `set row=` itself stays a record and marks nothing, since its other callers
# (agent-land after a close, credit-backfill) write the row's state themselves. The owner is agent unless named.
# --free also refuses a row another active item works: fleet-dispatch route links from a record a kick may have
# overtaken (ar-6518). Without it the row is linked as before, since agent-land's Task: link names its row on purpose.
cmd_link() {
  local usage="usage: agent-queue link <slug> <board>:<id> [profile=<p>] [owner=<o>] [--free]"
  local slug="${1:?$usage}" to="${2:-}" f had owner=agent kv kept=() free=''
  shift 2 || true
  [[ "$to" =~ ^[a-z0-9][a-z0-9._-]*:[a-z][a-z0-9]*-[0-9]+$ ]] || die "$usage"
  for kv in "$@"; do
    case "$kv" in profile=?*) kept+=("$kv") ;; owner=?*) owner=${kv#owner=} ;; --free) free=1 ;; *) die "$usage" ;; esac
  done
  f="$(find_item "$slug" any)"; [ -n "$f" ] || die "no item: $slug"
  had="$(item_row "$f")"
  [ -z "$had" ] || die "$slug already works row $had: agent-queue set $slug row=$to moves it"
  [ -z "$free" ] || had="$(collect_rows $ACTIVE | jq -r --arg r "$to" --arg s "$slug" 'first(.[] | select(.row == $r and .slug != $s) | .slug) // empty')" ||
    die "could not read the queue to link $slug to $to"
  [ -z "$free" ] || [ -z "$had" ] || die "row $to is worked by active item $had, not linked to $slug"
  cmd_set "$slug" "row=$to" "owner=$owner" ${kept[@]+"${kept[@]}"} || return
  f="$(find_item "$slug" any)" || return 0
  command -v notes >/dev/null || return 0
  case "$(state_of "$f")" in
    queued) mark_row "$f" start ;;
    done) [ "$(fm_get "$f" status)" != ok ] || close_row_on_item "$slug" "$f" linked ;;
    *) mark_row "$f" run ;;
  esac
}

# repoint_row <slug> <file> <row> <profile> <owner> -- an active item re-pointed to another row
# (`set row=` or `from=board:`) no longer works <row> (on <profile> and <owner>, as it was before the
# set), so that row is un-started now instead of reading as board_orphan_started until reap's orphan
# pass, and the row it works now is marked as a move to its state would mark it (mark_row). A row
# another active item names is that item's, and a done item's rows are its close's business.
repoint_row() {
  local slug=$1 f=$2 row=$3 prof=$4 other
  [ "$(state_of "$f")" != done ] && command -v notes >/dev/null || return 0
  other="$(collect_rows $ACTIVE | jq -r --arg r "$row" --arg s "$slug" 'first(.[] | select(.row == $r and .slug != $s) | .slug) // empty')" ||
    { echo "agent-queue: $slug left row ${row#*:}, not un-started: the queue could not be read" >&2; return 0; }
  if [ -n "$other" ]; then :
  elif unstart_row "$row" "$prof" "$5"; then
    echo "$slug: board row ${row#*:} on ${row%%:*} un-started, the item works another row"
  else
    echo "agent-queue: $slug left board row ${row#*:} on ${row%%:*}, not un-started; if it is still started: $UNSTART_HINT" >&2
  fi
  case "$(state_of "$f")" in queued) mark_row "$f" start ;; *) mark_row "$f" run ;; esac
}

# cmd_rehome <row-id> --from <project> --board <project> [--profile <p>] [--owner agent|human] -- every
# active item working board row <row-id> on the board <from> left now works it on <board> (row:, and
# profile:/owner: when given; a `from: board:` naming the old row follows it). `notes ptask move --project`
# calls it after a move: the row keeps its id and its started mark, so the item's row: named a board that
# no longer held it, and close_row_on_item, mark_row and fleet-dispatch's close_row acted on that board
# (ar-5938; agent-land found the row by id since ar-2751). Ids are minted per board prefix, so an item on
# another board with the same id is left alone. Not `set row=`: that un-starts the row the item leaves,
# and that row left with the move. The item's project: stays, it is the work's project, not the row's.
# `--to <new-id> --slug <slug>`: the row kept its board and took a new id (store-sync's board driver on a
# clash, ar-6517), and only that item was its; the old id is the other host's row, left as it stands.
cmd_rehome() {
  local id="${1:-}" from="" board="" prof="" owner="" to="" only="" slug f rb rows n=0 old
  [[ "$id" =~ ^[A-Za-z][A-Za-z0-9_-]*-[0-9]+$ ]] || die "usage: agent-queue rehome <row-id> --from <project> --board <project> [--profile <p>] [--owner agent|human] [--to <new-id> --slug <slug>]"
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --from) from="${2:?--from needs a project}"; shift 2 ;;
      --board) board="${2:?--board needs a project}"; shift 2 ;;
      --profile) prof="${2:?--profile needs a name}"; shift 2 ;;
      --owner) owner="${2:?--owner needs agent or human}"; shift 2 ;;
      --to) to="${2:?--to needs a row id}"; shift 2 ;;
      --slug) only="${2:?--slug needs an item}"; shift 2 ;;
      *) die "rehome: unknown argument: $1" ;;
    esac
  done
  [ -n "$board" ] && [ -n "$from" ] || die "rehome needs --from <project> and --board <project>"
  case "$owner" in '' | agent | human) ;; *) die "rehome --owner is agent or human, not $owner" ;; esac
  # A new id is one item's: every item on the old id would take the other host's items with it.
  [ -z "$to" ] || { [[ "$to" =~ ^[A-Za-z][A-Za-z0-9_-]*-[0-9]+$ ]] && [ -n "$only" ] && [ "$to" != "$id" ]; } || die "rehome --to needs a row id and --slug <slug>"
  [ -z "$only" ] || [ -n "$to" ] || die "rehome --slug goes with --to: a row that moved boards takes every item on it"
  [ -n "$to" ] || to=$id
  lock
  rows="$(collect_rows $ACTIVE)" || die "could not read the queue"
  while IFS=$'\t' read -r slug rb; do
    [ -n "$slug" ] && { [ -z "$only" ] || [ "$slug" = "$only" ]; } || continue
    # The same board by name, or by owner when the map folds one project's board into another's.
    [ "${rb,,}" = "${from,,}" ] || { [ -n "$(project_resolve "$rb")" ] && [ "$(project_resolve "$rb")" = "$(project_resolve "$from")" ]; } || continue
    f="$(find_item "$slug" any)"; [ -n "$f" ] || continue
    old="$rb:$id"
    fm_set "$f" row "$board:$to"
    [ "$(fm_get "$f" from)" != "board:$old" ] || fm_set "$f" from "board:$board:$to"
    [ -z "$prof" ] || fm_set "$f" profile "$prof"
    [ -z "$owner" ] || fm_set "$f" owner "$owner"
    item_event item-set "$f" --why "row=$board:$to (the row moved $([ "$to" = "$id" ] && echo boards || echo "from $id"))"
    echo "$slug: row $board:$to"
    n=$((n + 1))
  done < <(jq -r --arg id "${id,,}" '.[] | select((.row // "" | ascii_downcase) | endswith(":" + $id)) | [.slug, (.row | sub(":[^:]*$"; ""))] | @tsv' <<<"$rows")
}

# unstart_row <row> <profile> <owner> [<why>] -- un-start that board row through notes, the rows' one
# writer (the agent owner's flag and the profile as mark_row gives them); given a why, drop it
# undelivered instead (return --drop). Fails when notes does, with the command to run by hand in
# UNSTART_HINT. The caller has let the queue lock go. The row a shaped-in-place return hands back (AQ_SHAPED_ROW,
# cmd_return) is cleaned first (clear_shaping_row), and one that cannot be stays started, so no pass reads it open with
# "Change no code" on it (ar-8899).
unstart_row() {
  local row=$1 prof=$2 flag=() verb=unstart why=()
  case "$3" in '' | agent) flag=(--owner agent) ;; esac
  [ -z "${4-}" ] || { verb=drop why=(--why "$4"); }
  UNSTART_HINT="notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} $verb ${row#*:}${4:+ --why <why>}"
  [ "$row" != "${AQ_SHAPED_ROW:-}" ] || clear_shaping_row "$row" "$prof" "$3" || return 1
  command -v notes >/dev/null &&
    notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" "$verb" "${row#*:}" ${why[@]+"${why[@]}"} >/dev/null 2>&1
}

# takes_feed <board> <id> <feed> -> "<profile><US><owner>" of the open or started row <id> on <board> in a
# `notes board --json` feed, nothing when no row matches; US is \x1f, so an empty profile keeps its place.
takes_feed() {
  jq -r --arg p "$1" --arg k "$2" 'first(.rows[]? | select(.project == $p and .id == $k and (.state == "open" or .state == "doing"))
    | [.profile // "", .owner // "agent"] | join("\u001f")) // empty' <<<"$3" 2>/dev/null
}

# unstart_takes <board>:<id>... -- each taken row un-started under its own profile and owner, unless a live item still
# takes or works it (live_owner row). A row no longer open is left. Fails when notes does, naming the row.
unstart_takes() {
  local t feed hit prof owner flag rc=0
  command -v notes >/dev/null || return 0
  feed="$(notes board --json 2>/dev/null)" || { echo "agent-queue: taken rows not un-started: notes board --json failed" >&2; return 1; }
  for t in "$@"; do
    [ -z "$(live_owner row "$t")" ] || continue
    hit="$(takes_feed "${t%%:*}" "${t#*:}" "$feed")"
    [ -n "$hit" ] || continue
    IFS=$'\x1f' read -r prof owner <<<"$hit"
    flag=()
    [ "$owner" != agent ] || flag=(--owner agent)
    notes ${prof:+--profile "$prof"} ptask "${t%%:*}" "${flag[@]}" unstart "${t#*:}" >/dev/null 2>&1 ||
      { echo "agent-queue: taken row ${t#*:} on ${t%%:*} not un-started: notes ${prof:+--profile $prof }ptask ${t%%:*} ${flag[*]} unstart ${t#*:}" >&2; rc=1; }
  done
  return "$rc"
}

# retask <slug> [task...] -- replace a queued item's task, from args or stdin like add: the correction
# for a task that holds a wrong fact, since the task is what its session is briefed with. A started
# item is refused: its session already has the brief, so tell the session instead. The header stays
# as filed (its row, title and holds); `set title=` when the correction changes what the item is
# called, `set type= area=` when it changes its kind.
# The row is the task's record, so its brief is rewritten first (row_brief, `notes ptask edit
# --brief`), and the item's body is then the snapshot of the new task; a row that cannot be
# rewritten leaves both as they were.
cmd_retask() {
  local slug="${1:?usage: agent-queue retask <slug> [task...]}" f text tmp was cm row prof flag=() words out
  shift
  if [ $# -gt 0 ]; then text="$*"; elif [ ! -t 0 ]; then text="$(cat)"; fi
  [ -n "$(printf '%s' "${text:-}" | tr -d '[:space:]')" ] || die "no task: pass it as arguments or on stdin"
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug"
  [ "$(state_of "$f")" = queued ] || die "$slug is $(state_of "$f"): its session already has the brief; tell the session"
  row="$(item_row "$f")"
  if [ -n "$row" ]; then
    prof="$(fm_get "$f" profile)"
    case "$(fm_get "$f" owner)" in '' | agent) flag=(--owner agent) ;; esac
    # notes writes the row and may call agent-queue: the lock goes first, as in cmd_move (ar-3025).
    unlock
    command -v notes >/dev/null || die "$slug: no notes on PATH to rewrite its board row ${row#*:}"
    words="$(notes board --json 2>/dev/null | jq -r --arg p "${row%%:*}" --arg k "${row#*:}" \
      'first(.rows[]? | select(.project == $p and .id == $k) | .text) // empty')"
    [ -n "$words" ] || die "$slug: its board row ${row#*:} is not open on ${row%%:*}, so nothing was rewritten"
    out="$(notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" edit "${row#*:}" --allow-unbriefed "--brief=$(row_brief "$words" "$text")" 2>&1)" ||
      die "$slug: its board row ${row#*:} on ${row%%:*} was not rewritten, so neither was the item: ${out##*$'\n'}"
    lock
    f="$(find_item "$slug")"
    [ -n "$f" ] && [ "$(state_of "$f")" = queued ] ||
      die "$slug started while its row was rewritten: row ${row#*:} has the new brief, its session the old; tell the session"
  fi
  was="$(fm_body "$f" | awk 'NR==1')" cm="$(fm_comments "$f")"
  item_write_ok "$f"
  tmp="$(mktemp "$(dirname "$f")/.retask.XXXXXX")" || die "cannot write in $(dirname "$f")"
  # The comment block is the human's word to the item, not its task: the new task keeps it.
  { awk '{ print } $0 == "---" { exit }' "$f"; printf '%s\n' "$text"; [ -z "$cm" ] || printf '\n## Comments\n%s\n' "$cm"; } > "$tmp" && mv -- "$tmp" "$f"
  item_event item-set "$f" --why "task rewritten, was: $was"
  echo "$slug: task rewritten"
}

# comment <slug> [--by <author>] [text...] -- add one line, `<UTC time> <author>: <text>`, to an active item's
# `## Comments` block (COMMENTS_AWK), from args or stdin like add, on one line. A comment is what the human (or an
# agent) tells the item's next run: it stays on the item through a requeue, and `show --json` returns it as
# `comments`, never in `task`, so a brief prints it once. A done item is refused: its run is over.
# The author is the calling session's id or item (cancel_who), as cancel records cancelled_by:; a caller with
# neither (the hub, agent-web, which drop both) names it with --by; only at a terminal (stderr a tty) is it `human`
# by default, so a script or service that lost its session env cannot write as the human. A session's --by is refused.
cmd_comment() {
  local usage="usage: agent-queue comment <slug> [--by <author>] [text...]"
  local slug="${1:?$usage}" by="" text="" who f cm line tmp
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --by) by="${2:?--by needs an author}"; shift 2 ;;
      --) shift; break ;;
      -*) die "$usage" ;;
      *) break ;;
    esac
  done
  who="$(cancel_who)"
  if [ -n "$who" ]; then
    [ -z "$by" ] || die "comment --by is for a caller with no session or item: from a session the author is $who"
    by="$who"
  fi
  if [ -z "$by" ]; then [ -t 2 ] && by=human || die "comment from a script or service needs --by <author>"; fi
  [[ "$by" =~ ^[A-Za-z0-9][A-Za-z0-9._@/:-]*$ && "$by" != *: ]] || die "--by is one word of letters, digits and ._@/:- not ending in a colon: $by"
  if [ $# -gt 0 ]; then text="$*"; elif [ ! -t 0 ]; then text="$(cat)"; fi
  text="$(oneline "${text:-}" | tr -d '\001-\037\177')"
  [ -n "$text" ] || die "no comment: pass it as arguments or on stdin"
  line="$(now_utc) $by: $text"
  lock
  f="$(find_item "$slug")"; [ -n "$f" ] || die "nothing active with slug $slug: a done item's run is over"
  cm="$(fm_comments "$f")"
  item_write_ok "$f"
  tmp="$(mktemp "$(dirname "$f")/.comment.XXXXXX")" || die "cannot write in $(dirname "$f")"
  # The file without its trailing blank lines, then the line: under the block when there is one, else a new block.
  { printf '%s' "$(cat -- "$f")"; [ -n "$cm" ] || printf '\n\n## Comments'; printf '\n%s\n' "$line"; } > "$tmp" && mv -- "$tmp" "$f" ||
    { rm -f -- "$tmp"; die "$slug: the comment was not written"; }
  unlock
  item_event item-set "$f" --why "comment by $by"
  echo "$slug: commented"
}

# attribute <slug> -- credit an item by the files its PR changed, repo-relative paths on stdin.
# The candidates are the registry projects with a `path` in the item's repo (its project's `repo`,
# else the project itself). The one owning the most changed files gets the item, and every one
# owning any is recorded in `touches:`. No file under a path, or a tie for the most, leaves
# `project:` as it is. agent-land runs it on a merge. Prints what it recorded, or nothing.
cmd_attribute() {
  [ $# -eq 1 ] || die "usage: agent-queue attribute <slug> < changed-paths"
  local f project res win touches
  [ -f "$AQ_MAP" ] || return 0
  lock
  f="$(find_item "$1" any)"; [ -n "$f" ] || die "no item: $1"
  project="$(fm_get "$f" project)"
  res="$(credit_of "$project")" || die "could not read $AQ_MAP"
  [ -n "$res" ] || return 0
  win="${res%%$'\t'*}" touches="${res#*$'\t'}"
  fm_set "$f" touches "$touches"
  if [ -n "$win" ] && [ "$win" != "$project" ]; then
    fm_set "$f" project "$win"
    echo "credited to $win (touches $touches)"
  else
    echo "touches $touches"
  fi
}

# credit_of <project> < changed-paths -> "<winner>\t<touches>", or nothing when no path matches: the
# attribution rule itself, shared by `attribute` (which records it), `credit-of` (which only prints
# it, for credit-backfill) and session-outcomes. A path is an app's when it is under the app's tracker
# `path`, else when one of its directories is named after the app (infra/flux/apps/prod/<app>/,
# store/<app>/). The winner owns the most paths, and is empty on a tie.
credit_of() {
  jq -nRr --slurpfile m "$AQ_MAP" --arg p "$1" '
    ($m[0].trackers // {}) as $t
    | (($t[$p] | objects | .repo) // $p) as $repo
    | [$t | to_entries[] | select((.value | objects | .repo) == $repo and (.value.path // "") != "")
       | {key, dir: (.value.path | rtrimstr("/") + "/")}] as $cands
    | [inputs | select(. != "") | . as $f
       | [$cands[] | .dir as $d | select($f | startswith($d)) | .key] as $in
       | if $in != [] then $in[] else ($f | split("/") | .[0:-1]) as $ds | $cands[] | select(.key as $k | $ds | index($k)) | .key end]
    | group_by(.) | map({key: .[0], n: length})
    | sort_by(-.n, .key)
    | select(length > 0)
    | (if length > 1 and .[0].n == .[1].n then "" else .[0].key end) + "\t" + (map(.key) | sort | join(" "))'
}

# grant-names <slug> -> the names an agent-hold grant can give that item (src/queue/hold.rs item_grant_names), space-separated: what agent-land asks
# agent-hold covers --for, so a hold's grant reads the same names for a PR as for its item's start.
cmd_grant_names() {
  # gate: none
  [ $# -eq 1 ] || die "usage: agent-queue grant-names <slug>"
  local f; f="$(find_item "$1")"
  [ -n "$f" ] || die "no item $1"
  aq_store grant-names "$f" || store_rc $?
}

cmd_credit_of() {
  [ $# -eq 1 ] || die "usage: agent-queue credit-of <project> < changed-paths"
  [ -f "$AQ_MAP" ] || return 0
  credit_of "$1" || die "could not read $AQ_MAP"
}

# END_REASONS and UNRATED_ENDS: lib/end-reasons.sh.
check_end() { case " $END_REASONS " in *" $1 "*) ;; *) die "end_reason is one of: $END_REASONS, not $1" ;; esac; }

# set_item <slug> [file] -> the item set writes: with no file, the slug's active item, else its newest finished one;
# a file only when it is a finished item of that slug (under done/, holding slug: <slug>). An active item is its
# slug's one, which the slug itself names.
set_item() {
  if [ -z "$2" ]; then
    find_item "$1" any | grep . || die "no item: $1"
    return
  fi
  local f done
  [[ "$2" == *.md ]] && f="$(realpath -e -- "$2" 2>/dev/null)" || die "--file $2: no such item file"
  done="$(realpath -e -- "$AQ_DIR/done")" && [[ "$f" == "$done"/*/*.md ]] ||
    die "--file $2 is no finished item: it names a file under $AQ_DIR/done/ (agent-queue list --json --state done gives .file)"
  [ "$(fm_get "$f" slug)" = "$1" ] || die "--file $2 is not an item of $1 (its slug: is $(fm_get "$f" slug))"
  printf '%s\n' "$f"
}

# set_file_keys <key=value>... -- refuse, with --file, a key whose check or row write reads the slug's own item
# (check_pr_claim, check_tags, check_after, the plan owner, takes, repoint_row): it would judge the wrong run.
set_file_keys() {
  local kv
  for kv in "$@"; do
    case "${kv%%=*}" in pr | open_pr | tags | after | plan | phases | takes | row | from) die "--file writes a run's record fields; ${kv%%=*}= reads the slug's own item, so set it without --file" ;; esac
  done
}

# client_set_guard <set args...> -- `set <slug> project=<p>` moves an item into a project: refused for a
# client's project as an add is (`store client-refuse`, src/queue/additem.rs).
client_set_guard() {
  local a
  for a in "$@"; do
    case "$a" in project=?*) aq_store client-refuse --map "$AQ_MAP" --project "${a#project=}" || exit 1 ;; esac
  done
}

# row_prio_write <file> <priority> -- put the item's new priority on its board row through notes (`ptask
# tag --add`, which replaces the row's one priority tag), as gate_row writes a tag, so the row the
# queue order reads (row_prios) says it too. An item with no row has only its own line. Says the
# command to run by hand when notes fails.
row_prio_write() {
  aq_story row-prio-write --file "$1" --priority "$2" || store_rc $?
}

# row_brief <row words> <body> -> the brief a row holds for the task <body>: the body whole, markers
# off (an unclosed one cut at its opener), less its first line when that line is the row's own
# words, so a one-line task adds no brief and a long title the row was cut from stays whole. The
# row is the task's one record (QUEUE.md); notes stores a brief line shaped like a task escaped, so
# a checklist in it is never a child row.
row_brief() { aq_store row-brief --words "$1" --body "$2" || store_rc $?; }

# cause_owner <tags> [slug]: refuses when a live item other than <slug> already carries one of <tags>'
# `cause:`, so one red has one owner: triage's red fixes, fix-red's hand-queued ones and a session's
# own claim all come through add, and set and reopen check it too. A later phase of the same plan
# (AQ_ITEM_PLAN, add --plan) is the same work. Under the lock, so two filers cannot both pass.
# gate: aq-cause-owner
cause_owner() { [[ " $1 " == *" cause:"?* ]] || return 0; owner_check --tags "$1" --self "${2:-}"; }

# plan_phase_owner <slug> <plan file> <phase>...: refuses when a live item other than <slug> or the calling
# session's own item already holds one of the phases, whatever its slug: ar-3247 was queued as a plan's P4
# while ar-3228 built it under a row's slug, and both ran (2026-11-18).
plan_phase_owner() {
  local s="$1" file="$2"
  shift 2
  [ -n "$file" ] || return 0
  owner_check --self "$s" --plan "$file" --phases "$*"
}
