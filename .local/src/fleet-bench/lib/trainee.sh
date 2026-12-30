# shellcheck shell=bash
# fleet-bench lib/trainee.sh: The scorecard's Trainee section, bash until P254 ports the scorecard: its pool read runs `fleet-dispatch trainee-pool`, a crate tool the Rust may not run as a program (tests/lint-layers.py spawn).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# nearest_promotion_line: the one pair and class of `model-lane score --dry` (BENCH_PROMOTE_CMD) that fails the
# fewest bars, with each bar as that command words it (one `; ` clause is one failed bar); ties go to the class
# then the pair. The bars live in model-lane, so this reads its trainee lines (`trainee <class> <pair>: stays:
# <bar>; <bar>` or `: would promote`) and keeps no figure of its own. A pair with no classed work, a promoted
# class and a retire have no such line. A harness refusal (`stays: <why>`, every one names harnesses.json) is
# no bar and no distance: it ranks after every pair failing bars. Lines that name a verdict and match none of
# this read `?`, never "no pair". A class whose kind (the word before the `/`) kinds.json bars to trainees
# is no pair the floor can feed, so it is dropped (store nearest-promotion, by dispatch's own kind rule).
nearest_promotion_line() {
  local out
  out=$($BENCH_PROMOTE_CMD 2>/dev/null) || { echo "- Nearest to promotion: ? (model-lane score --dry unreadable)"; return 0; }
  bench_store nearest-promotion --kinds "$BENCH_KINDS" <<<"$out" || echo "- Nearest to promotion: ? (store nearest-promotion unreadable)"
}

# trainee_days <now>: one line for each of the last 7 UTC days, newest first: the items a free agent landed that
# day (done items with outcome landed, finished that day, whose lane_run is a lane trainee run in BENCH_LANE_LOG,
# the pairs table's own join, and whose agent is not claude: a row it redid, or landed for a trainee, keeps the
# item's trainee field), and on a day with none the floor's causes from BENCH_TRAINEE_FLOOR_LOG (fleet-dispatch
# trainee_floor_record), so a day that landed nothing says why after the journal that held it rolled (ar-10582).
# The read starts a day before the oldest day: --since goes by the done/<date> an item is filed under, and one
# filed late on the day before can finish on the oldest day (ar-11531); the store keeps only the 7 days' finishes.
# An unreadable queue reads ?.
trainee_days() {
  local items
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_MODELS" --since "$(date -u -d "@$(( $1 - 7 * 86400 ))" +%F)" 2>/dev/null) || { echo "- Last 7 days: ? (the queue's done items unreadable)"; return 0; }
  bench_store trainee-days --now "$1" --lanes "$BENCH_LANE_LOG" --floor "$BENCH_TRAINEE_FLOOR_LOG" <<<"$items"
}

# trainee_section <now>: the trainee ladder in the scorecard. Per pair (lane trainee in model-lane's log,
# the models table's own join): runs, approved (the batch review's ok), rejected (redo), landed (done ok
# with a PR, outcome landed). Then the pool and the floor as fleet-dispatch reads them (BENCH_TRAINEE_CMD),
# and the pair class nearest to promotion with the bars it still fails (nearest_promotion_line).
trainee_section() {
  local j p rows
  echo "## Trainee"
  echo
  echo "Free-model pairs on easy rows, over the last ${BENCH_QUEUE_DAYS} days: runs logged under lane trainee (a promoted pair's direct runs log there too, with no review), approved and rejected by the batch review or the run's own outcome, landed is done ok with a PR, split by what the review changed first (the item's \`review_fix\`: none, small; a landing the review did not record counts in neither, and a rejected diff is the Rejected column). Pool is the open agent-board rows a trainee takes, with the commonest refusal; floor is whether dispatch starts trainee runs at the time this scorecard ran, and why not (\`fleet-dispatch trainee-pool\`). Nearest to promotion is the pair and class that fails the fewest bars of \`model-lane score --dry\`, with each bar it fails. Last 7 days counts the items a free agent landed each UTC day (a row Claude landed, its redo of a rejected diff or its landing of an approved one, is not one), and on a day with none names why the floor started no trainee run, each cause with the host whose pass logged it (\`trainee-floor.jsonl\` in the dispatch store)."
  echo
  if p=$($BENCH_TRAINEE_CMD 2>/dev/null) && bench_store trainee-pool <<<"$p" 2>/dev/null; then :
  else
    echo "- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)"
  fi
  nearest_promotion_line
  trainee_days "$1"
  j=$(bench_store models-read --now "$1" --by lane --read-cache "$BENCH_READ_CACHE") || { echo "- Pairs: ? (queue, outcomes or run-type profiles unreadable)"; return 0; }
  echo
  rows=$(bench_store trainee-pairs <<<"$j" 2>/dev/null) || { echo "- Pairs: no trainee runs in the window"; return 0; }
  echo "| Pair | Runs | Approved | Rejected | Landed | Landed as is | Landed with a small fix |"
  echo "|---|---|---|---|---|---|---|"
  printf '%s\n' "$rows"
}
# Rust or bash: Rust, `src/bench/` (P254 ports the scorecard): the trainee-pool read is a crate tool the Rust may not spawn yet | carried by: ar-8003 (P254) | system: telemetry
