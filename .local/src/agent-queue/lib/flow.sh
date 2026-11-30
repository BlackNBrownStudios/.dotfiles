# shellcheck shell=bash
# flow.sh - agent-queue stats --flow, the queue flow per local day from the chain record (notes log --steps).
# Sourced by agent-queue; split out because agent-queue is at its file cap (shape-grow).

# flow_steps <since day> -> {<local day>: its flow}, for each local day from <since> to today, from the chain
# record: one `notes log --steps --from <day> --to <next day> --json` per day (midnight to midnight, so 23
# or 25 hours when the clocks move), its arrivals per step and done's ok, failed and cancelled split.
# queued and started count arrivals, so a requeue or restart counts again; wait and run are the dwell of
# what left queued and running, lead runs from the add. A day that ended before the record saw its first
# queue item is left out, since the record cannot count it. Fails naming the day notes could not read.
flow_steps() {
  local d=$1 today next out all='{}'
  today=$(date +%F)
  while [[ ! "$d" > "$today" ]]; do
    next=$(date -d "$d +1 day" +%F)
    out=$(notes log --steps --from "$d" --to "$next" --json 2>/dev/null) && jq -e '.steps | type == "array"' <<<"$out" >/dev/null 2>&1 ||
      { echo "agent-queue: notes log --steps could not be read for $d, so stats --flow has no figures" >&2; return 1; }
    all=$(jq -c --arg d "$d" --argjson end "$(date -d "$next" +%s)" '. as $all | input
      | if .items_since == null or (.items_since | fromdateiso8601) >= $end then $all else
        (.steps | INDEX(.step)) as $s
        | def dwell($n): {n: $s[$n].dwell_n, p50: $s[$n].dwell_p50_min, p90: $s[$n].dwell_p90_min};
        $all + {($d): {queued: $s.queued.in_24h, started: $s.running.in_24h, waiting: $s.waiting.in_24h,
          review: $s.review.in_24h, done: $s.done.in_24h, ok: $s.done.done_ok, failed: $s.done.done_failed,
          cancelled: $s.done.done_cancelled,
          lead_minutes: {n: $s.done.lead_n, p50: $s.done.lead_p50_min, p90: $s.done.lead_p90_min},
          wait_minutes: dwell("queued"), run_minutes: dwell("running")}} end' <<<"$all"$'\n'"$out") || return 1
    d=$next
  done
  printf '%s\n' "$all"
}
