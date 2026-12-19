#!/usr/bin/env bats
# store-sync's pull feed (feed-pulled.sh): the chain-shaped lines a pull writes to .sync/pulled.jsonl for coord-watch, from queue moves and peers' intake-ledger lines.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 6 (estimated: three tests of two peers each, cut from store_sync_items.bats)

load 'common'

# ar-7518: the chain record is each machine's own, so a coordinator on the workstation slept five hours
# through a close made on razer-laptop. The pull feed is what every peer learns of another's item moves.
@test "a pull that brings an item into a new state writes one chain-shaped line to the pull feed; the clone's own writes and an edit in place write none (ar-7518)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" feed_b="$SANDBOX/b/.sync/pulled.jsonl"
  mkdir -p "$SANDBOX/b/queue/running"
  printf 'slug: x-p2\nproject: p\ntitle: the second phase\nrow: p:ar-90\npr: \n---\nbody\n' > "$SANDBOX/b/queue/running/x-p2.md"
  run on b
  assert_success
  [ ! -e "$feed_b" ] || fail "the clone that wrote the item fed its own write: $(cat "$feed_b")"
  run on a
  assert_success
  run jq -c '[.action, .id, .item, .to, .from, .text, .by, (.why | test("^new -> running, pulled by store-sync from "))]' "$feed_a"
  assert_output '["item-added","ar-90","x-p2","running","p","the second phase","store-sync",true]'
  # The close: b moves it to done with its PR and status, as agent-queue writes it.
  mkdir -p "$SANDBOX/b/queue/done/2026-12-03"
  # The close rewrites the body past git's rename similarity, so the move comes as a delete plus an add.
  { sed 's/^pr: $/pr: o\/r#5/; s/^---$/status: ok\n---/; /^body$/d' "$SANDBOX/b/queue/running/x-p2.md"; seq -f 'outcome line %g' 40; } \
    > "$SANDBOX/b/queue/done/2026-12-03/x-p2.md"
  rm "$SANDBOX/b/queue/running/x-p2.md"
  run on b
  run on a
  assert_success
  run jq -c 'select(.action == "item-moved") | [.id, .to, .pr, (.why | sub(" from .*"; ""))]' "$feed_a"
  assert_output '["ar-90","done","o/r#5","running -> done (ok), pulled by store-sync"]'
  [ "$(jq -r .ts "$feed_a" | grep -cE '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}\.[0-9]{9}[+-][0-9]{2}:[0-9]{2}$')" = 2 ] ||
    fail "a ts is not the record's local form: $(jq -r .ts "$feed_a")"
  # Negative control: an edit in place (no state change) and a path that is not an item feed nothing.
  printf 'cost_usd: 1\n' >> "$SANDBOX/b/queue/done/2026-12-03/x-p2.md"
  echo '{"n":1}' >> "$SANDBOX/b/queue/events.jsonl"
  run on b
  run on a
  assert_success
  assert_equal "$(wc -l < "$feed_a")" 2
}

# ar-10400: ar-10172 was filed on razer-laptop by inbox-triage from a coordinator's outbox line (#from/ffa8ec4e).
# The filing went to that host's chain record and its synced intake ledger only, so the workstation's
# coordinator slept 19h. The pull feed carries the ledger line, re-stamped at the pull, and coord-watch wakes on it.
@test "a pull that brings a peer's intake-ledger filing feeds it re-stamped, and coord-watch armed after its stamp wakes on its #from/ (ar-10400)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" feed_b="$SANDBOX/b/.sync/pulled.jsonl" stamp='2026-12-17T13:20:20.995698179-08:00'
  mkdir -p "$SANDBOX/b/intake/razer-laptop"
  jq -nc --arg ts "$stamp" '{ts: $ts, action: "filed", from: "agent-runtime", to: "agent-runtime", lane: "agent",
      text: "#agent #from/ffa8ec4e #origin/plan feat(agent-runtime): kblab crate (P1) #normal", id: "ar-10172",
      why: "model: plan phase row", row: "feat(dispatch): kblab crate (P1)", by: "inbox-triage", stage: "intake"}' \
    > "$SANDBOX/b/intake/razer-laptop/2026-12-17.jsonl"
  # Negative control: a file under intake/ that is not a ledger day feeds nothing.
  echo '{"action":"filed","text":"#from/ffa8ec4e stray"}' > "$SANDBOX/b/intake/razer-laptop/notes.jsonl"
  run on b
  assert_success
  [ ! -e "$feed_b" ] || fail "the clone that wrote the ledger line fed its own write: $(cat "$feed_b")"
  run on a
  assert_success
  # A pull that feeds nothing writes no feed file, which is the bug: read it as empty.
  local fed; fed=$(jq -c '[.action, .id, .by, .why]' "$feed_a" 2>/dev/null || :)
  assert_equal "$fed" "[\"filed\",\"ar-10172\",\"inbox-triage\",\"model: plan phase row; pulled by store-sync from razer-laptop, stamped $stamp\"]"
  local pulled; pulled=$(jq -r .ts "$feed_a")
  [[ "$pulled" > "$stamp" ]] || fail "the line kept its own stamp, which a watch armed after it drops: $pulled"
  # coord-watch, armed after the filing's stamp and before the pull, as the kblab coordinator was.
  printf '# p\n## Follow-through\n- [ ] ar-10162 the epic\n' > "$SANDBOX/plan.md"
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID=ffa8ec4e-0000-0000-0000-000000000000 \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" --since '2026-12-17T13:21:00.0-08:00' < "$feed_a"
  assert_success
  assert_output --partial 'filed ar-10172 to=agent-runtime why=model: plan phase row; pulled by store-sync from razer-laptop'
  # Negative control: another session's watch does not wake on it.
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID=0badc0de-0000-0000-0000-000000000000 \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" < "$feed_a"
  assert_success
  assert_output ''
}

# ar-10587: a dispatch step (fleet-dispatch's requeue, hold, reap; a land; a promote) reached only its writer's chain
# record, and no host imports the lease holder's, so a coordinator anywhere else never woke on one. The writer's intake
# ledger now keeps it (notes-cli intake_ledger.rs is_dispatch_step) and the pull feed carries it. On the lease holder a
# worker's step also arrives by the holder's import, so a line the record already holds is not fed a second time.
@test "a pull that brings the lease holder's dispatch step feeds it, coord-watch off the holder wakes on it, and a line the record holds already is not fed again (ar-10587)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" day=2026-12-18 requeued failed
  requeued=$(jq -nc '{ts: "2026-12-18T17:20:00.000000000-08:00", action: "requeued", from: "game", to: "", lane: "",
      text: "PR green with nobody on it: land try 1", by: "fleet-dispatch", stage: "dispatch", item: "fix-crash", pr: "o/game#12"}')
  failed=$(jq -nc '{ts: "2026-12-18T17:21:00.000000000-08:00", action: "land-failed", from: "game", to: "", lane: "",
      text: "checks red", by: "fix-other", stage: "land", item: "fix-other", pr: "o/game#13"}')
  mkdir -p "$SANDBOX/b/intake/razer-laptop"
  printf '%s\n%s\n' "$requeued" "$failed" > "$SANDBOX/b/intake/razer-laptop/$day.jsonl"
  # a's own record holds the land-failed already, word for word, as the lease holder's import of a worker leaves it.
  export PULLED_RECORD="$SANDBOX/a-record.jsonl"
  printf '%s\n' '{"ts":"2026-12-18T17:00:00-08:00","action":"started"}' "$failed" > "$PULLED_RECORD"
  run on b
  assert_success
  run on a
  assert_success
  run jq -c '[.action, .item, .pr, .by]' "$feed_a"
  assert_output '["requeued","fix-crash","o/game#12","fleet-dispatch"]'
  # coord-watch on a, off the lease holder, tracking the item: it wakes on the holder's requeue.
  printf '# p\n## Follow-through\n- [ ] fix-crash the crash fix lands\n' > "$SANDBOX/plan.md"
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID= \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" --since '2026-12-18T17:25:00.0-08:00' < "$feed_a"
  assert_success
  assert_output --partial 'requeued fix-crash pr=o/game#12 why=pulled by store-sync from razer-laptop'
  # NEGATIVE CONTROL: with no record holding it, the land-failed is fed (the dedupe, not the feed, held it back).
  echo '{"ts":"2026-12-18T17:22:00.000000000-08:00","action":"land-failed","from":"game","text":"checks red again","by":"fix-other","stage":"land","item":"fix-other"}' \
    >> "$SANDBOX/b/intake/razer-laptop/$day.jsonl"
  run on b
  run on a
  assert_success
  assert_equal "$(jq -r 'select(.action == "land-failed") | .text' "$feed_a")" 'checks red again'
}
