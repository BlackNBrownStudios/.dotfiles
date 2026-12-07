# shellcheck shell=bash
# This file is SOURCED by fleet-bench, never executed.
#
# progress.sh - the session sample log: sealed segments in progress.d/, then the live file the
# sampler appends to. Every sync of ~/.agent hashed, committed and pushed the whole log under the
# store's sync lock: at 86 MB that was about 4 s of CPU a sync against 0.5 s with a 2 MB live tail,
# and every queue write waited behind it (ar-6914). A sealed segment never changes, so git reuses
# its blob and a sync carries only the tail. The caller sets PROGRESS and defines now and say.

: "${BENCH_PROGRESS_SEAL_BYTES:=4194304}"   # past this the live file seals: the most of it a store sync re-hashes and pushes
# Each segment is named by its first sample's epoch (ten digits until 2286, so C order is time
# order), with _<n> after a name already taken, and is never written again.
PROGRESS_SEALED="${PROGRESS%/*}/progress.d"
# A seal takes it exclusive and a read shared, so a read never sees a segment both moved and not.
PROGRESS_LOCK="${PROGRESS%/*}/.progress.lock"

# has_progress: any sample at all.
has_progress() { [ -s "$PROGRESS" ] || compgen -G "$PROGRESS_SEALED/*.jsonl" >/dev/null; }

# progress_cat [since]: every sample row in epoch order. With <since>, a segment whose successor
# starts before it holds no row from <since> on and is skipped; the caller still filters rows.
progress_cat() {
  local LC_COLLATE=C
  has_progress || return 0
  (
    flock -s 7 || true
    since="${1:-0}" prev=""
    for f in "$PROGRESS_SEALED"/*.jsonl; do
      [ -f "$f" ] || continue
      first=${f##*/}; first=${first%.jsonl}; first=${first%%_*}
      if [ -n "$prev" ] && ! { [[ "$first" =~ ^[0-9]+$ ]] && [ "$first" -lt "$since" ]; }; then cat -- "$prev"; fi
      prev=$f
    done
    [ -z "$prev" ] || cat -- "$prev"
    [ ! -f "$PROGRESS" ] || cat -- "$PROGRESS"
  ) 7>>"$PROGRESS_LOCK"
}

# progress_newest: the newest sample's rows, read from the newest file alone (the live file, else the last
# sealed segment): a sample is appended in one write after any seal, so its rows never span two files.
# latest_live's whole-history read was 2.9 s of the 102 MB log, on the epics critical path (ar-7871).
progress_newest() {
  local LC_COLLATE=C
  has_progress || return 0
  (
    flock -s 7 || true
    f=$PROGRESS
    if [ ! -s "$f" ]; then
      f=""
      for s in "$PROGRESS_SEALED"/*.jsonl; do [ -f "$s" ] && f=$s; done
    fi
    [ -z "$f" ] || jq -cs '(map(.epoch) | max) as $l | .[] | select(.epoch == $l)' "$f"
  ) 7>>"$PROGRESS_LOCK"
}

# progress_since <epoch>: the progress rows from an hour before it on, so a flow from that epoch
# has the sample before it and the whole history is not slurped.
# bounded: a number (epoch seconds, count or limit), not a collection
progress_since() { jq -c --argjson a "$(($1 - 3600))" 'select(.epoch >= $a)' <(progress_cat "$(($1 - 3600))"); }

# progress_append <rows>: seal the live file past BENCH_PROGRESS_SEAL_BYTES, then append the rows.
# A seal that fails leaves the live file growing and says so; the rows still go in. A sample's rows go in
# one write after the seal, so they never span two files: progress_newest reads the newest file alone.
progress_append() {
  local size first seg n=0
  size=$(stat -c%s "$PROGRESS" 2>/dev/null || stat -f%z "$PROGRESS" 2>/dev/null || echo 0)
  if [ "$size" -ge "$BENCH_PROGRESS_SEAL_BYTES" ]; then
    first=$(head -n 1 "$PROGRESS" | jq -r '.epoch // empty' 2>/dev/null)
    [[ "$first" =~ ^[0-9]+$ ]] || first=$(now)
    seg="$PROGRESS_SEALED/$first.jsonl"
    while [ -e "$seg" ]; do n=$((n + 1)); seg="$PROGRESS_SEALED/${first}_$n.jsonl"; done
    { mkdir -p "$PROGRESS_SEALED" && ( flock -x 7 || true; mv -- "$PROGRESS" "$seg" ) 7>>"$PROGRESS_LOCK"; } \
      || say "could not seal $PROGRESS into $seg; it keeps growing"
  fi
  printf '%s\n' "$1" >> "$PROGRESS"
}
