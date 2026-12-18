# shellcheck shell=bash
# fleet-dispatch lib/after-rows.sh: reap's step that moves a queued plan phase held on the phase before it back to its
# board row, gated on that phase's row (reap_steps in settle.sh runs it).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# reap_after_rows -- a queued plan phase held only on after: items goes back to its board row gated #after/<their
# rows> (agent-queue return writes the gates, return_gates), so the queue holds only work that can start now. Its
# row comes back when the phase before it closes ok (agent-queue pull_after), or on the next pass once that phase
# records an open PR: the gate then reads clear stacked (gate.rs open_row), pull_closed_after pulls the row and
# promote puts the stack slug on its after:. add --plan still files every phase as an item: a session's story row
# goes through intake, so no row id exists to gate on at the add (ar-7422). A phase whose after: item has no row
# yet waits for triage to file it; only a chain's root is returned, and return takes the queued items after it.
# A phase whose after: item records a PR stays queued: its gate would read clear stacked, promote would queue it
# again and the next pass return it, every pass (hold.rs after_hold holds one it cannot stack, such as two open PRs).
# Why: 49 of 194 queued items were later phases nothing could start (2026-12-17, ar-10196).
reap_after_rows() {
  local slug out roots err stamp d="$FLEET_DISPATCH_DIR/after-rows-failed"
  err=$(scratch_mktemp) || return 0
  if ! roots=$(active_items | jq -rs '
    # A returnable phase: queued, no red, validate or shaping item, a plan and a row, held only on live items that each
    # have a row and no PR. A phase the human filed goes too: it returns to its own story row, which keeps the work (return_chain
    # holds no item with a row). Then, to a fixed point, drop one a queued item outside the set waits after: return would
    # take that one too.
    def words: (. // "") | if type == "array" then join(" ") else tostring end | split(" ");
    def keep($q): . as $s | ($s | map(.slug)) as $in
      | ($s | map(select(.slug as $x | all($q[]; (.slug | IN($in[])) or (.after | words | index([$x])) == null))))
      | if length == ($s | length) then . else keep($q) end;
    (map({key: .slug, value: ((.row // "") != "" and (.open_pr // "") == "" and (.pr // "") == "")}) | from_entries) as $gates
    | map(select(.state == "queued")) as $q
    | [$q[] | select((.plan // "") != "" and (.row // "") != ""
          and ((.tags | words) - ["red", "validate", "shaping"]) == (.tags | words))
        | ((.hold // "") | capture("^after (?<d>[A-Za-z0-9._-]+( [A-Za-z0-9._-]+)*)$").d // null) as $d
        | select($d != null) | {slug, deps: ($d | split(" "))}
        | select(all(.deps[]; $gates[.] == true))] | keep($q) as $c
    | ($c | map(.slug)) as $cs
    | $c[] | select(any(.deps[]; IN($cs[])) | not) | .slug' 2>"$err"); then
    logline "reap: plan phases held on another phase were not read: $(tail -n 1 "$err")"
  fi
  rm -f "$err"
  while IFS= read -r slug; do
    [ -n "$slug" ] || continue
    stamp="$d/$slug"
    if out=$(AQ_RETURN_QUEUED=1 agent-queue return "$slug" --why "a later plan phase waits on its board row, gated on the phase before it, not in the queue" </dev/null 2>&1); then
      rm -f "$stamp"
      logline "reap: plan phase $slug returned to its board row, gated on the row of each item it waits after${out:+: ${out//$'\n'/; }}"
      continue
    fi
    # A return that closed the item but left a row started or ungated says so: the item is no longer queued.
    if [ "$(item_state "$slug")" = done ]; then
      rm -f "$stamp"
      logline "reap: plan phase $slug returned, but its board row did not finish the move: ${out##*$'\n'}"
      continue
    fi
    # The same failure is logged once, not every pass; a changed one is logged again.
    [ "$(cat "$stamp" 2>/dev/null)" != "${out##*$'\n'}" ] || continue
    mkdir -p "$d" && printf '%s\n' "${out##*$'\n'}" > "$stamp"
    logline "reap: plan phase $slug stays queued: agent-queue return failed: ${out##*$'\n'}"
  done <<<"$roots"
}
