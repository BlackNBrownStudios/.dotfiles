# shellcheck shell=bash
# The setup and helpers fleet_dispatch_run_harness_part2.bats and its parts share, so CI shards can spread the parts (ar-8486).


# ar-7337: the bar's line under each worker (firing alerts, 7-day failure rate, last boot, why) reads this snapshot, never ssh.
# done_on <slug> <host> <outcome> [finished] -- a finished item that ran on <host>, in the queue's done/ for today.
done_on() {
  local d="$AGENT_QUEUE_DIR/done/$(date -u +%F)"
  mkdir -p "$d"
  printf 'slug: %s\nproject: game\ntitle: t\nhost: %s\nstatus: ok\noutcome: %s\nfinished: %s\n' \
    "$1" "$2" "$3" "${4:-$(date -u +%FT%TZ)}" > "$d/20261202-000000-$1.md"
}
