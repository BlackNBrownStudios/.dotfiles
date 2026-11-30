# flow.jq - fleet-dispatch stats' flow by the hour, from `notes log --steps --json` (the chain record):
# arrivals at queued (added_), at running (started_) and at done (done_) over 1h, 6h and 24h, and failed_24h.
def flow_hours: (.steps | INDEX(.step)) as $s
  | [1, 6, 24] | map(. as $h | {("added_\($h)h"): $s.queued["in_\($h)h"], ("started_\($h)h"): $s.running["in_\($h)h"],
      ("done_\($h)h"): $s.done["in_\($h)h"]}) | add + {failed_24h: $s.done.done_failed};
