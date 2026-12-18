# shellcheck shell=bash
# fleet-dispatch lib/held-rows.sh: the queue holds only work that can start now. Reap's steps that move a held queued
# item back to its board row carrying its gate, and a waiting item whose ask has gone unanswered too long; and the
# starved branch that names a held item still queued (reap_steps in settle.sh runs the steps, starved_side the check).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The human's rule (plan pasted-content-id-65a2-ng-the-misty-pancake P4, 2026-12-17): an `at:` hold this many hours
# out or less is work about to start and stays queued; one further out waits on its row gated #at/.
HELD_AT_NEAR_H=24
# A waiting item whose pending ask is older than this goes back to its row gated #ask/ and its session closes.
ASK_AGED_H=48

# HELD_JQ -- the jq defs reap_held_rows and held_queued share, on `agent-queue list --json --brief` items, with
# --argjson h HELD_AT_NEAR_H; one home for what a board row can carry, so the check names only what the reap moves:
#   row_kind: a queued item a board row can stand in for: it has a row, no PR of its own (a return would strand
#     it, ask_home), no red, validate or shaping tag (their own paths settle them, ar-10196), and no `from: item:`:
#     an after-deploy or after-merge step or a lander another item filed carries fields a row cannot (ask_home),
#     and its at: is a deploy's own wait (plan P2 runs those steps as job items).
#   deps: the slugs of an `after <slugs>` hold, else null.
#   gates: over every active item, slug -> it has a row and no PR, so an #after/ gate on its row can stand in for it.
#   far_at: its hold is an `at:YYYY-MM-DDTHH:MM` more than $h hours out; local times both, so string order is time order.
#   core_held: dispatch's outside_mark recorded the core-only policy on it and it has no hold of its own.
#   shared: over every active item, row -> two or more items name it. return un-starts the row with no owner check,
#     so an item whose row another live item works (an ask-resume item on its asker's row) is never returned.
#   returnable($g; $sh): row_kind, its row in no $sh, and held after items $g gates, core-only, or far_at;
#     returnable_why says which.
#   keep($q): of a set of queued items, to a fixed point, those no queued item of $q outside the set waits after:
#     agent-queue return takes an item's queued followers with it, so returning one would move that one too.
#   ask_carried($q): held on a pending ask, and its row can carry that wait as row_carries reads it (a row, no PR,
#     pushed branch or salvage, no item of $q after it): what reap_ask_held returns. Any other waits queued on its
#     ask by design (settle_item, ar-10131), so it is no trip.
HELD_JQ='
  def hold: (.hold // "") | tostring;
  def has_pr: ((.pr // "") + (.open_pr // "")) != "";
  def words: (. // "") | tostring | split(" ");
  def row_kind: (.row // "") != "" and (has_pr | not) and ((.from // "") | tostring | startswith("item:") | not)
    and ((.tags | words) - ["red", "validate", "shaping"]) == (.tags | words);
  def deps: hold | capture("^after (?<d>[A-Za-z0-9._-]+( [A-Za-z0-9._-]+)*)$").d // null | if . == null then null else split(" ") end;
  def gates: map({key: .slug, value: ((.row // "") != "" and (has_pr | not))}) | from_entries;
  def shared: [.[] | (.row // "") | select(. != "")] | group_by(.) | map(select(length > 1) | {key: .[0], value: true}) | from_entries;
  def far_at: hold | test("^at:[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}$") and .[3:] > (now + $h * 3600 | strflocaltime("%Y-%m-%dT%H:%M"));
  def core_held: hold == "" and ((.outside_hold // "") | startswith("core-only:"));
  def returnable($g; $sh): row_kind and ($sh[.row] | not) and (deps as $d | if $d != null then all($d[]; $g[.] == true) else core_held or far_at end);
  def returnable_why: if deps != null then "waits after \(deps | join(" "))" elif core_held then .outside_hold | split(",")[0]
    else "held until \(hold[3:])" end;
  def keep($q): . as $s | ($s | map(.slug)) as $in
    | ($s | map(select(.slug as $x | all($q[]; (.slug | IN($in[])) or ([(.after // "") | tostring | scan("[^ ,]+")] | index([$x])) == null))))
    | if length == ($s | length) then . else keep($q) end;
  def ask_carried($q): .slug as $x | (hold | test("^ask:[^ ]+ \\(pending\\)"))
    and ((.row // "") != "" or ((.from // "") | tostring | startswith("board:")))
    and (has_pr | not) and (.branch // "") == "" and (.salvage // "") == ""
    and all($q[]; ([(.after // "") | tostring | scan("[^ ,]+")] | index([$x])) == null);'

# reap_held_rows -- a queued item held on something its board row can carry goes back to that row with the gate
# (agent-queue return, AQ_RETURN_QUEUED=1; return_gates writes them), so the queue holds only work that can start now:
#   - held only on after: items that are each live with a row and no PR: gated #after/<their rows>. Its row comes back
#     when that item closes ok (agent-queue pull_after), or on the next pass once a plan phase it waits after records
#     an open PR: the gate then reads clear stacked (gate.rs open_row), pull_closed_after pulls the row and promote
#     puts the stack slug on its after:. add --plan still files every phase as an item: a session's story row goes
#     through intake, so no row id exists to gate on at the add (ar-7422). One whose after: item has no row yet waits
#     for triage to file it. One whose after: item records a PR stays queued: as a plan phase its gate would read
#     clear stacked, promote would queue it again and the next pass return it (hold.rs after_hold holds one it cannot
#     stack, such as two open PRs).
#   - held by the core-only policy (outside_mark's `core-only:` outside_hold): the row carries no tag for it, since
#     every promote path runs core_gate (row_start_gate) and refuses the row until the project or its epic changes.
#   - held by an `at:` more than HELD_AT_NEAR_H out: gated #at/<day>/<time>.
# Only a chain's root is returned: return takes the queued items after it, each gated #after/ on the one before.
# Never a red, validate or shaping item, one with its own PR (row_kind), or one a queued item outside the set waits
# after (that one would go too).
# Why: of 194 queued items on 2026-12-17, 49 were later plan phases (ar-10196), 11 were held core-only and 20 more
# waited on an at: days out: work nothing could start, counted as the queue (ar-10197).
reap_held_rows() {
  local slug why out roots err stamp d="$DIR/held-rows-failed"
  err=$(scratch_mktemp) || return 0
  # A fresh read: reap_settle_after has just moved items. Brief: the steps read no item's task.
  # bounded: an hour count
  if ! roots=$(agent-queue list --json --brief --state active 2>/dev/null | jq -rs --argjson h "$HELD_AT_NEAR_H" "$HELD_JQ"'
    gates as $g | shared as $sh | map(select(.state == "queued")) as $q
    | [$q[] | select(returnable($g; $sh)) | {slug, deps: (deps // []), why: returnable_why}] | keep($q) as $c
    | ($c | map(.slug)) as $cs
    | $c[] | select(any(.deps[]; IN($cs[])) | not) | [.slug, .why] | @tsv' 2>"$err"); then
    logline "reap: held queue items were not read: $(tail -n 1 "$err")"
  fi
  rm -f "$err"
  while IFS=$'\t' read -r slug why; do
    [ -n "$slug" ] || continue
    stamp="$d/$slug"
    if out=$(AQ_RETURN_QUEUED=1 agent-queue return "$slug" --why "held in the queue ($why): it waits on its board row, which carries its gate" </dev/null 2>&1); then
      rm -f "$stamp"
      logline "reap: held item $slug returned to its board row ($why)${out:+: ${out//$'\n'/; }}"
      continue
    fi
    # A return that closed the item but left a row started or ungated says so: the item is no longer queued.
    if [ "$(item_state "$slug")" = done ]; then
      rm -f "$stamp"
      logline "reap: held item $slug returned, but its board row did not finish the move: ${out##*$'\n'}"
      continue
    fi
    # The same failure is logged once, not every pass; a changed one is logged again.
    [ "$(cat "$stamp" 2>/dev/null)" != "${out##*$'\n'}" ] || continue
    mkdir -p "$d" && printf '%s\n' "${out##*$'\n'}" > "$stamp"
    logline "reap: held item $slug stays queued: agent-queue return failed: ${out##*$'\n'}"
  done <<<"$roots"
}

# reap_ask_aged -- a waiting item whose pending ask (item_ask) was posted over ASK_AGED_H ago, and whose row can carry
# that wait (row_carries: a row, no PR, pushed branch, salvage or queued follower), goes where ask_home puts a wait on
# the human: its row, gated #ask/<id>. The return closes the window dispatch opened for it (agent-queue cancel_close),
# and the answer starts the row again, or reopens the item (agent-queue reopen, returned_open). Only an item dispatch
# started (`origin:`): a session the human opened by hand is theirs to close. One with an `open_pr:` stays (row_carries
# reads only `pr:`, and a return would strand it). One its row cannot carry stays in
# waiting/, ask_home's rule: a return would strand its PR, and adopt-prs would land it past the ask (ar-7309, ar-8774).
# Why: on 2026-12-17, 5 of the 13 waiting items had waited on an ask for over a week, each holding a session while
# nothing could move it (ar-10197); those with a PR still wait in waiting/.
reap_ask_aged() {
  local it slug a id asks created t cut out stamp d="$DIR/ask-aged-failed"
  cut=$(( $(date +%s) - ASK_AGED_H * 3600 ))
  asks=$(open_asks) || { logline "reap: agent-ask was not read, so no waiting item on an old ask moved"; return 0; }
  while IFS= read -r it; do
    slug=$(jq -r '.slug // empty' <<<"$it"); [ -n "$slug" ] || continue
    a=$(item_ask "$slug" "$it" "$asks") && [ -n "$a" ] || continue
    id=${a%%=*}
    created=$(awk -F'\t' -v id="$id" '$1 == id { print $12; exit }' <<<"$asks")
    t=$(date -d "$created" +%s 2>/dev/null) && [ "$t" -lt "$cut" ] || continue
    # Last: it lists the queue (queued_followers), so only an item whose ask is old pays for that read.
    row_carries "$it" || continue
    stamp="$d/$slug"
    if out=$(ask_home "$slug" "$it" "$a" waiting "its ask $id has waited over ${ASK_AGED_H}h"); then
      rm -f "$stamp"
      logline "reap: waiting item $slug $out, its session closed: the ask has waited over ${ASK_AGED_H}h"
      continue
    fi
    [ -e "$stamp" ] || { mkdir -p "$d" && : > "$stamp"; logline "reap: waiting item $slug stays in waiting/ on ask $id, over ${ASK_AGED_H}h old: its row did not take it"; }
  done < <(agent-queue list --json --state waiting 2>/dev/null | jq -c 'select(.state == "waiting" and (.origin // "") != "" and (.open_pr // "") == "")' 2>/dev/null)
}

# held_queued <cut epoch> -> one line for each queued item reap_held_rows would return (returnable, keep), or one
# held on a pending ask that reap_ask_held would return to its row (ask_carried), queued before <cut>: a reap step that failed
# (its log says why) or a path that queued a held item. Nothing when the queue cannot be read: starved names an
# unreadable queue on its own lines. A hold no reap step moves (pr:, rbw:, an after: on an item with no row or a PR)
# is no trip here: nothing would clear it.
held_queued() {
  # bounded: an epoch second; an hour count
  agent-queue list --json --brief --state active 2>/dev/null | jq -rs --argjson h "$HELD_AT_NEAR_H" --argjson cut "$1" "$HELD_JQ"'
    gates as $g | shared as $sh | map(select(.state == "queued")) as $q
    | ([$q[] | select(returnable($g; $sh))] | keep($q)) + [$q[] | select(ask_carried($q))]
    | .[] | ([.queued, .requeued] | map(select(type == "string") | try fromdateiso8601 catch null) | max) as $t
    | select($t != null and $t < $cut)
    | "\(.slug) (\(if hold != "" then hold else .outside_hold | split(",")[0] end), queued \(.requeued // .queued))"' 2>/dev/null
}
