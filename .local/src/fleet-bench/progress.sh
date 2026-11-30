# shellcheck shell=bash
# This file is SOURCED by fleet-bench, never executed.
#
# progress.sh - the session sample log: sealed segments in progress.d/, then the live file the
# sampler appends to. Every sync of ~/.agent hashed, committed and pushed the whole log under the
# store's sync lock: at 86 MB that was about 4 s of CPU a sync against 0.5 s with a 2 MB live tail,
# and every queue write waited behind it (ar-6914). A sealed segment never changes, so git reuses
# its blob and a sync carries only the tail. The caller sets PROGRESS and defines now and say.

: "${BENCH_PROGRESS_SEAL_BYTES:=4194304}"   # past this the live file seals: the most of it a store sync re-hashes and pushes
PROGRESS_SEALED="${PROGRESS%/*}/progress.d"   # each segment named by its first sample's epoch, never written again

# has_progress: any sample at all.
has_progress() { [ -s "$PROGRESS" ] || compgen -G "$PROGRESS_SEALED/*.jsonl" >/dev/null; }

# progress_cat [since]: every sample row in epoch order. With <since>, a segment whose successor
# starts at or before it holds no row from <since> on and is skipped; the caller still filters rows.
progress_cat() {
  local since="${1:-0}" f prev="" first
  for f in "$PROGRESS_SEALED"/*.jsonl; do
    [ -f "$f" ] || continue
    first=${f##*/}; first=${first%.jsonl}
    if [ -n "$prev" ] && ! { [[ "$first" =~ ^[0-9]+$ ]] && [ "$first" -le "$since" ]; }; then cat -- "$prev"; fi
    prev=$f
  done
  [ -z "$prev" ] || cat -- "$prev"
  [ ! -f "$PROGRESS" ] || cat -- "$PROGRESS"
}

# progress_since <epoch>: the progress rows from an hour before it on, so a flow from that epoch
# has the sample before it and the whole history is not slurped.
progress_since() { jq -c --argjson a "$(($1 - 3600))" 'select(.epoch >= $a)' <(progress_cat "$(($1 - 3600))"); }

# progress_append <rows>: seal the live file past BENCH_PROGRESS_SEAL_BYTES, then append the rows.
# The sampler calls it under its lock, so the live file is empty only between the mv and the append.
progress_append() {
  local size first seg
  size=$(stat -c%s "$PROGRESS" 2>/dev/null || stat -f%z "$PROGRESS" 2>/dev/null || echo 0)
  if [ "$size" -ge "$BENCH_PROGRESS_SEAL_BYTES" ]; then
    first=$(head -n 1 "$PROGRESS" | jq -r '.epoch // empty' 2>/dev/null)
    [[ "$first" =~ ^[0-9]+$ ]] || first=$(now)
    seg="$PROGRESS_SEALED/$first.jsonl"
    # A segment of that name already (a peer sealed the same tail): append to it, keeping every row.
    if ! mkdir -p "$PROGRESS_SEALED"; then say "could not create $PROGRESS_SEALED; $PROGRESS keeps growing"
    elif [ -e "$seg" ]; then cat -- "$PROGRESS" >> "$seg" && rm -f -- "$PROGRESS"
    else mv -- "$PROGRESS" "$seg"; fi
  fi
  printf '%s\n' "$1" >> "$PROGRESS"
}
