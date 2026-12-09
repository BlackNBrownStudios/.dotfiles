# shellcheck shell=bash
# The setup and helpers fleet_dispatch_kick.bats and its parts share, so CI shards can spread the parts (ar-8486).


# ar-7893: the pass read its room once, at its window's shut, so a close during its starts freed a slot no one read
# until the next pass, while that close's kick stood down as "a pass is in its start phase".
# close_during_starts: two queued items and room for one; the pass's first start closes the one live session
# (the fleet state drops it) and, unless NO_WAKE is set, a wake lands, as that close's would.
close_during_starts() {
  two_items
  export ACCT_FLEET_CAP=2 DISPATCH_PER_PASS=2
  fleet_state 0; cp "$FLEET_STATE_FILE" "$NOTES_FIXTURE/state-closed"
  fleet_state 1 1
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"
if [ ! -e "$NOTES_FIXTURE/closed" ]; then
  : > "$NOTES_FIXTURE/closed"; cp "$NOTES_FIXTURE/state-closed" "$FLEET_STATE_FILE"
  [ -n "${NO_WAKE:-}" ] || echo "1796000000 test: a session closed" > "$FLEET_DISPATCH_DIR/.wake"
fi
case "$*" in *repos/app*) echo app-agent-1 ;; *) echo game-agent-1 ;; esac'
}


# ar-5068: one kick started 5 items in 2 min 37 s, one launch after another, and a timed pass waits KICK_WAIT_S
# (120 s) for a kick's lock; a cap of one start a kick hid it, and the fleet started one session a minute. A round
# launches its picks at once (ar-4935).
five_items() {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  export DISPATCH_PER_PASS=0   # no pass cap: the room is the five units the pace target leaves
  export ACCT_FLEET_CAP=5
  wt_counted 'echo "game-agent-$k"'
  local i
  for i in 1 2 3; do agent-queue add --project game --slug "g$i" "game $i" >/dev/null; done
  for i in 1 2; do agent-queue add --project app --slug "a$i" "app $i" >/dev/null; done
}

queued_n() { find "$AGENT_QUEUE_DIR/queued" -name '*.md' 2>/dev/null | grep -c .; }

running_n() { find "$AGENT_QUEUE_DIR/running" -name '*.md' 2>/dev/null | grep -c .; }

# wt_counted <body>: a wt stub that logs its call and runs <body> with $k, its call's number, counted under a lock
# (launches run at once, so a bare read-and-write of the count would hand two of them one number).
wt_counted() {
  stub wt "k=\$(flock '$SANDBOX/wt.lock' bash -c 'n=\$(( \$(cat \"\$1\" 2>/dev/null || echo 0) + 1 )); echo \$n > \"\$1\"; echo \$n' _ '$SANDBOX/wt.n')
echo \"wt \$*\" >> \"\$NOTES_FIXTURE/calls.log\"
$1"
}


# wake_left_unread: .wake moved after the read .wake-read notes, as an exit line leaves it (ar-7894).
wake_left_unread() {
  [ "$(cut -d' ' -f2- "$FLEET_DISPATCH_DIR/.wake-read")" != "$(stat -c %y "$FLEET_DISPATCH_DIR/.wake")" ] || fail "the exit line noted the wake it left as read"
}
