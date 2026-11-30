# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# bench-progress.sh - fleet-bench's session sample log, kept as sealed segments plus a live tail.
# The caller sets PROGRESS (the live file), PROGRESS_SEALED (the segment dir),
# BENCH_PROGRESS_SEAL_BYTES, and defines now and say.
#
# The session samples are the sealed segments in epoch order, then the live file. Every sync of
# ~/.agent hashed, committed and pushed the whole log under the store's sync lock: at 86 MB that was
# about 4 s of CPU a sync against 0.5 s with a 2 MB live tail, and every queue write waited behind
# it (ar-6914). A sealed segment never changes, so git reuses its blob and a sync carries the tail.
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
# seal_progress: past BENCH_PROGRESS_SEAL_BYTES, move the live file to a segment named by its first
# sample's epoch. Run by the sampler under its lock, right before it appends, so the live file is
# empty only between this mv and that append.
seal_progress() {
  local size first seg
  size=$(stat -c%s "$PROGRESS" 2>/dev/null || stat -f%z "$PROGRESS" 2>/dev/null || echo 0)
  [ "$size" -ge "$BENCH_PROGRESS_SEAL_BYTES" ] || return 0
  first=$(head -n 1 "$PROGRESS" | jq -r '.epoch // empty' 2>/dev/null)
  [[ "$first" =~ ^[0-9]+$ ]] || first=$(now)
  seg="$PROGRESS_SEALED/$first.jsonl"
  mkdir -p "$PROGRESS_SEALED" || return 1
  # A segment of that name already (a peer sealed the same tail): append, which keeps every row.
  if [ -e "$seg" ]; then cat -- "$PROGRESS" >> "$seg" && rm -f -- "$PROGRESS"; else mv -- "$PROGRESS" "$seg"; fi
}
