#!/usr/bin/env bats
# agent-hold: the durable fleet-wide pause. `check` is what a resource gate (run.sh's slot
# helper) calls, so its exit code is the contract a shell loop obeys.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  HOLD="$REPO_ROOT/.local/bin/agent-hold"
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  # Record pages instead of sending them.
  NOTIFY_LOG="$SANDBOX/notify.log"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\n' "$NOTIFY_LOG" > "$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/agent-notify"
}

@test "check is free (exit 0) when nothing is held" {
  run "$HOLD" check unity-tests
  assert_success
  assert_output ''
}

@test "a write pushes the holds at once with store-sync --now --bg, a read pushes nothing (ar-8390)" {
  printf '#!/usr/bin/env bash\necho "store-sync $* hook=$AGENT_STORE_HOOK" >> "%s"\n' "$SANDBOX/sync.log" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  "$HOLD" set arc-pod-docker --kind resource --by fleet-dispatch "pod docker"
  # The hook's own sync runs with AGENT_STORE_HOOK set, so a write it makes starts no second sync.
  assert_equal "$(cat "$SANDBOX/sync.log")" "store-sync --now --bg hook=1"
  "$HOLD" check arc-pod-docker || true
  "$HOLD" list >/dev/null
  assert_equal "$(wc -l < "$SANDBOX/sync.log")" 1
  "$HOLD" release arc-pod-docker --by fleet-dispatch
  assert_equal "$(wc -l < "$SANDBOX/sync.log")" 2
  # Under the hook's own sync, and for holds outside the store, a write starts none.
  AGENT_STORE_HOOK=1 "$HOLD" set a --by x "r"
  AGENT_HOLD_DIR="$SANDBOX/elsewhere" "$HOLD" set b --by x "r"
  assert_equal "$(wc -l < "$SANDBOX/sync.log")" 2
}

@test "set then check reports the hold and exits 1" {
  run "$HOLD" set unity-tests --by coordinator "96 C, too many editors"
  assert_success
  run "$HOLD" check unity-tests
  assert_failure 1
  assert_output --partial 'by coordinator: 96 C, too many editors'
}

@test "aged names each standing hold set a day ago or longer, pages high and exits 1, and releases none (ar-4471, ar-4645)" {
  run "$HOLD" aged
  assert_success
  back() { sed -i "s/^since: .*/since: $(date -d "-$2 days" +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/$1"; }
  "$HOLD" set fresh --by human --until '+12 hours' "new"
  "$HOLD" set old --kind resource --by fleet-dispatch "kept on purpose"
  back old 2
  run "$HOLD" aged
  assert_failure 1
  assert_line --index 0 --regexp '^old: held 2d, since .* by fleet-dispatch: kept on purpose$'
  assert_line --index 1 --partial '1 hold(s) set 1 day(s) ago or longer'
  assert_line --index 2 'page: high'
  refute_output --partial 'fresh'
  run "$HOLD" check old
  assert_failure 1
  run "$HOLD" aged --days 3
  assert_success
  # A human hold ends by its until, so its age never pages (ar-6059); one with no until line (set
  # until released, ar-7723) is the human's to end, so it pages after a week.
  back fresh 2
  run "$HOLD" aged --days 1
  refute_output --partial 'fresh'
  sed -i '/^until: /d' "$AGENT_HOLD_DIR/fresh"
  back fresh 8
  run "$HOLD" aged
  assert_failure 1
  assert_line --index 0 --partial 'fresh: held 8d'
  # An empty since is unreadable, so it shows: date -d "" alone reads as today.
  sed -i "s/^since: .*/since: /" "$AGENT_HOLD_DIR/fresh"
  run "$HOLD" aged --days 3
  assert_failure 1
  assert_line --index 0 --partial 'fresh: held '
  assert_line --index 0 --partial 'since an unreadable time by human: new'
}

@test "aged leaves out a load hold and a claim however old, since neither waits on the human (ar-4645)" {
  back() { sed -i "s/^since: .*/since: $(date -d "-$2 days" +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/$1"; }
  "$HOLD" set unity --by fleet-pace "96 C"
  "$HOLD" claim mac-desktop --by agent-7 "store forms"
  back unity 2; back mac-desktop 2
  run "$HOLD" aged
  assert_success
  assert_output ''
}

@test "aged names an agent-ask hold like any resource hold, whether or not a sheet row is open: no reader joins the human- hold (ar-8574)" {
  back() { sed -i "s/^since: .*/since: $(date -d "-$2 days" +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/$1"; }
  local sheet="$HOME/.notes/lab/projects/current/demo/README.md"
  mkdir -p "${sheet%/*}"
  "$HOLD" set human-Ab12 --kind resource --by agent-ask "the human must: plug in the drive? (agent-ask Ab12, a row on the demo sheet); release when done"
  back human-Ab12 2
  # NEGATIVE CONTROL: before ar-8574 an open row naming the hold left it out of aged
  printf '%s\n' '- [ ] chore(demo): plug in the drive? (agent-ask Ab12; when done: agent-hold release human-Ab12) <!-- id:dm-1 -->' > "$sheet"
  run "$HOLD" aged
  assert_failure 1
  assert_line --index 0 --partial 'human-Ab12: held 2d'
  printf '%s\n' '- [x] chore(demo): plug in the drive? (agent-ask Ab12; when done: agent-hold release human-Ab12) <!-- id:dm-1 -->' > "$sheet"
  run "$HOLD" aged
  assert_failure 1
  assert_line --index 0 --partial 'human-Ab12: held 2d'
}

@test "set --by human needs --until at most 24h; past it check and list read it released and list --expired names it (ar-6059)" {
  run "$HOLD" set critical --kind resource --by human "lockdown"
  assert_failure 2
  assert_output --partial 'give --until'
  for u in '+25 hours' '-1 hour' 'not a time'; do
    run "$HOLD" set critical --kind resource --by human --until "$u" "lockdown"
    assert_failure 2
  done
  [ ! -e "$AGENT_HOLD_DIR/critical" ]
  run "$HOLD" set critical --kind resource --by human --until '+23 hours' "lockdown"
  assert_success
  run "$HOLD" show critical
  assert_line --regexp '^until: [0-9]{4}-'
  run "$HOLD" check critical --no-caller
  assert_failure 1
  run "$HOLD" list
  assert_output --partial 'critical'
  run "$HOLD" list --expired
  assert_output ''
  # An agent's hold may end on its own too.
  "$HOLD" set unity --by fleet-pace --until '+1 hour' "hot"
  # Past its until it reads released; the file stays for the release that restores what it lowered.
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/critical"
  run "$HOLD" check critical --no-caller
  assert_success
  assert_output --partial 'expired: critical'
  run "$HOLD" list
  refute_output --partial 'critical'
  assert_output --partial 'unity'
  run "$HOLD" list --kind resource
  assert_output ''
  run "$HOLD" list --expired
  assert_output --regexp '^critical	'
  refute_output --partial 'unity'
  # An until no date reads has passed.
  sed -i 's/^until: .*/until: soon/' "$AGENT_HOLD_DIR/unity"
  run "$HOLD" check unity --no-caller
  assert_success
  # An expired human hold is over: an agent may set the resource afresh, with its own since.
  sed -i 's/^since: .*/since: 2026-11-01T00:00:00-0800/' "$AGENT_HOLD_DIR/critical"
  run "$HOLD" set critical --kind resource --by coordinator "maintenance"
  assert_success
  run "$HOLD" show critical
  assert_line 'by: coordinator'
  refute_output --partial 'since: 2026-11-01'
  refute_output --partial 'until:'
  "$HOLD" release critical
  [ ! -e "$AGENT_HOLD_DIR/critical" ]
  # keep is gone: the until replaces it.
  run "$HOLD" keep critical --ask x
  assert_failure 2
}

@test "from an agent session, set --by human takes the human's words agent-ask said finds in the transcript (ar-6059)" {
  # A stub agent-ask: said passes only for the words in $SANDBOX/said, and logs its arguments.
  cat > "$SANDBOX/bin/agent-ask" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/said.log"
[ "\$1" = said ] || exit 2
[ "\$4" = "\$(cat "$SANDBOX/said")" ] || { echo "no words of the human's contain: \$4" >&2; exit 1; }
STUB
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  echo 'hold critical till tomorrow' > "$SANDBOX/said"
  # No quote from a session: refused, and nothing is written.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set critical --by human --until '+12 hours' "lockdown"
  assert_failure 2
  assert_output --partial "--quote '<their words>'"
  # Words the human did not type: refused.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set critical --by human --until '+12 hours' --quote 'lock critical down' "lockdown"
  assert_failure 1
  assert_output --partial 'no words of the human'
  [ ! -e "$AGENT_HOLD_DIR/critical" ]
  # --quote needs --by human, from inside a session.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set critical --by agent-7 --quote 'hold critical till tomorrow' "lockdown"
  assert_failure 2
  run "$HOLD" set critical --by human --until '+12 hours' --quote 'hold critical till tomorrow' "lockdown"
  assert_failure 2
  # Words the human did type, but not about this hold: refused before the transcript is read.
  echo 'yes, the critical-path one' > "$SANDBOX/said"
  : > "$SANDBOX/said.log"
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set critical --by human --until '+12 hours' --quote 'yes, the critical-path one' "lockdown"
  assert_failure 1
  assert_output --partial 'does not name critical'
  [ ! -s "$SANDBOX/said.log" ]
  echo 'hold critical till tomorrow' > "$SANDBOX/said"
  [ ! -e "$AGENT_HOLD_DIR/critical" ]
  # Their words: set, with the words on the hold, checked over the last hour.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set critical --by human --until '+12 hours' --quote 'hold critical till tomorrow' "lockdown"
  assert_success
  run "$HOLD" show critical
  assert_line 'by: human'
  assert_line 'quote: hold critical till tomorrow'
  grep -q '^said --since @[0-9]* hold critical till tomorrow$' "$SANDBOX/said.log"
  # A re-set needs words that pass again; refused, the hold stays as it was.
  echo 'other words' > "$SANDBOX/said"
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set critical --by human --until '+12 hours' --quote 'hold critical till tomorrow' "lockdown, longer"
  assert_failure 1
  run "$HOLD" show critical
  assert_line 'reason: lockdown'
}

# ar-12182: the human answered ask jNNGA6 "pause", but the hold's name was the session's, so no quote named it and
# the pause stood only on 24h holds sessions set again in their own names.
@test "set --by human --ask takes an ask the human answered pause as their word, lasting until released (ar-12182)" {
  mkdir -p "$SANDBOX/asks"
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && cat "%s/asks/$2"\n' "$SANDBOX" > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  # ask <id> <answer> <answered_by> [hours ago]: asked by session sid-1, its answer relayed in sid-r.
  ask() { printf 'question: Should I pause the ports?\nclaude_session: sid-1\nrelayed_by: sid-r\nanswer: %s\nanswered_by: %s\nanswered_at: %s\n' "$2" "$3" "$(date -d "-${4:-1} hours" +%Y-%m-%dT%H:%M:%S%z)" > "$SANDBOX/asks/$1"; }
  set_on() { run env CLAUDE_CODE_SESSION_ID="$1" AGENT_QUEUE_ITEM=ar-1 "$HOLD" set "${3:-rewrites}" --kind resource --by human --ask "$2" --until released "paused (ask $2)"; }
  ask go continue human
  ask agent pause agent
  ask old pause human 30
  ask ok pause human
  # Refused, nothing written: no such ask, another answer, an agent's answer, an answer over a day old.
  for id in none go agent old; do
    set_on sid-1 "$id"
    assert_failure 1
  done
  assert_output --partial 'over a day ago'
  # A session that neither asked it nor relayed its answer: refused.
  set_on sid-other ok
  assert_failure 1
  assert_output --partial "not this session's"
  # Outside a session, a caller that is not the human: refused (ar-11252).
  run env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM AGENT_CALLER_FAKE='{"kind":"machine","claude":false}' "$HOLD" set rewrites --kind resource --by human --ask ok --until released "paused"
  assert_failure 1
  [ ! -e "$AGENT_HOLD_DIR/rewrites" ]
  # --ask needs --by human, and is not given with --quote.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set rewrites --kind resource --by agent-7 --ask ok --until '+1 hour' "paused"
  assert_failure 2
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" set rewrites --kind resource --by human --ask ok --quote 'pause rewrites' --until released "paused"
  assert_failure 2
  # The human's pause answer, from the session it reopened with no human at it: held with no end, the ask on it.
  set_on sid-1 ok
  assert_success
  run "$HOLD" show rewrites
  assert_line 'by: human'
  assert_line 'ask: ok'
  refute_output --partial 'until:'
  run "$HOLD" check rewrites
  assert_failure 1
  # The relaying session may re-set the hold that stands on its ask; the ask sets no second resource.
  set_on sid-r ok
  assert_success
  set_on sid-1 ok other
  assert_failure 1
  assert_output --partial 'already paused rewrites'
  # It is the human's now: no session lifts it in its own name.
  run env CLAUDE_CODE_SESSION_ID=sid-2 "$HOLD" release rewrites --by agent-7
  assert_failure 1
  [ -e "$AGENT_HOLD_DIR/rewrites" ]
  # Once the human releases it, the same ask cannot set it again (a stale run replaying the pause).
  env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM "$HOLD" release rewrites --by human >/dev/null
  set_on sid-1 ok
  assert_failure 1
  [ ! -e "$AGENT_HOLD_DIR/rewrites" ]
}

@test "a release on the human's words puts them first in its audit line, which a long reason would otherwise cut off" {
  cat > "$SANDBOX/bin/agent-ask" <<STUB
#!/usr/bin/env bash
[ "\$1" = said ] || exit 2
STUB
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  unset AGENT_QUEUE_ITEM
  "$HOLD" set intake --kind resource --by human --until released "$(printf 'closed until the board is clean %.0s' {1..8})"
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" release intake --by human --quote 'did you not open the intake'
  assert_success
  run jq -r 'select(.action == "hold.released") | .to' "$HOME/.agent/audit/actions.jsonl"
  assert_output --partial "on the human's words: did you not open the intake"
}

@test "outside a session, --by human is the human's only when the caller is known to be them (ar-11252)" {
  unset CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM
  "$HOLD" set intake --kind resource --by human --until released "closed"
  local kind
  for kind in unknown machine; do
    export AGENT_CALLER_FAKE="{\"kind\":\"$kind\",\"claude\":false}"
    run "$HOLD" release intake --by human
    assert_failure 1
    assert_output --partial "the caller is $kind"
    [ -e "$AGENT_HOLD_DIR/intake" ]
    run "$HOLD" set critical --by human --until '+12 hours' "lockdown"
    assert_failure 1
    [ ! -e "$AGENT_HOLD_DIR/critical" ]
  done
  # NEGATIVE CONTROL: the human's shell releases it.
  unset AGENT_CALLER_FAKE
  run "$HOLD" release intake --by human
  assert_success
}

@test "set --by human --until released writes no end; release refuses it but --by human, from a session only on the human's words; aged pages it at 7 days (ar-7723)" {
  cat > "$SANDBOX/bin/agent-ask" <<STUB
#!/usr/bin/env bash
[ "\$1" = said ] || exit 2
[ "\$4" = "\$(cat "$SANDBOX/said")" ] || { echo "no words of the human's contain: \$4" >&2; exit 1; }
STUB
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  unset CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM
  run "$HOLD" set intake --kind resource --by human --until released "closed until the board is clean"
  assert_success
  run "$HOLD" show intake
  assert_line 'by: human'
  refute_output --partial 'until:'
  run "$HOLD" check intake --no-caller
  assert_failure 1
  # Anyone else's release is refused and the hold stays, a session's --by human too without the words.
  run "$HOLD" release intake
  assert_failure 1
  assert_output --partial 'only the human releases it'
  run "$HOLD" release intake --by inbox-triage
  assert_failure 1
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" release intake --by human
  assert_failure 2
  assert_output --partial "--quote '<their words>'"
  echo 'open intake again' > "$SANDBOX/said"
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" release intake --by human --quote 'yes go ahead'
  assert_failure 1
  assert_output --partial 'does not name intake'
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" release intake --by human --quote 'reopen intake please'
  assert_failure 1
  assert_output --partial 'no words of the human'
  run "$HOLD" release intake --by coordinator --quote 'open intake again'
  assert_failure 2
  # Outside a session there are no relayed words to check, so --quote is refused, as set refuses it.
  run "$HOLD" release intake --by human --quote 'open intake again'
  assert_failure 2
  assert_output --partial 'from inside a session'
  [ -e "$AGENT_HOLD_DIR/intake" ]
  # A day old it does not page; a week old it does. An agent's resource hold pages at a day.
  sed -i "s/^since: .*/since: $(date -d '-2 days' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/intake"
  "$HOLD" set chores --kind resource --by coordinator "parked"
  sed -i "s/^since: .*/since: $(date -d '-2 days' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/chores"
  run "$HOLD" aged
  assert_failure 1
  assert_output --partial 'chores: held 2d'
  refute_output --partial 'intake:'
  sed -i "s/^since: .*/since: $(date -d '-8 days' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/intake"
  run "$HOLD" aged
  assert_output --partial 'intake: held 8d'
  run "$HOLD" aged --days 1
  assert_output --partial 'intake: held 8d'
  # The human's shell, or a session on their words: released.
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$HOLD" release intake --by human --quote 'open intake again'
  assert_success
  assert_line 'released: intake'
  "$HOLD" set intake --kind resource --by human --until released "closed"
  run "$HOLD" release intake --by human
  assert_success
  grep -F 'outside any session' "$HOME/.agent/audit/actions.jsonl"
  # Past its until, the human's hold is over and anyone ends it.
  "$HOLD" set critical --kind resource --by human --until '+1 hour' "lockdown"
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/critical"
  run "$HOLD" release critical
  assert_success
}

@test "grant on the human's hold takes the human's grant answer naming the hold and each name, recorded beside it; an agent's hold grants as before (ar-6046)" {
  "$HOLD" set critical --kind resource --by human --until '+23 hours' "lockdown"
  sed -i "s/^since: .*/since: $(date -d '-4 days' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/critical"
  mkdir -p "$SANDBOX/asks"
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && cat "%s/asks/$2"\n' "$SANDBOX" > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  ask() { printf 'question: %s\nanswer: %s\nanswered_by: %s\nanswered_at: %s\ncontext: \n' "$2" "$3" "$4" "$(date -d "-${5:-1} hours" +%Y-%m-%dT%H:%M:%S%z)" > "$SANDBOX/asks/$1"; }
  # No ask: an agent's own word is refused.
  run "$HOLD" grant critical hc-1
  assert_failure 1
  assert_output --partial 'only the human grants'
  # A stopped session is told to requeue behind the hold, never to post a grant ask (plan P4).
  assert_output --partial 'agent-queue requeue <item> --hold critical'
  refute_output --partial 'agent-ask post'
  # Negative controls: answered hold, answered by an agent, about another hold, a name it does not
  # say, answered before since, a name only inside a longer id, a dot read as any character, no ask.
  ask a1 "May hc-1 run under the critical hold?" hold human
  ask a2 "May hc-1 run under the critical hold?" grant agent
  ask a3 "May hc-1 run under the critical-dns hold?" grant human
  ask a4 "May hc-1 run under the critical hold?" grant human
  ask a5 "May hc-1 run under the critical hold?" grant human 100
  ask a6 "May hc-10 run under the critical hold?" grant human
  ask a7 "May v1x2 run under the critical hold?" grant human
  for args in "a1 hc-1" "a2 hc-1" "a3 hc-1" "a4 hc-1 hc-2" "a5 hc-1" "a6 hc-1" "a7 v1.2" "missing hc-1"; do
    read -ra a <<<"$args"
    run "$HOLD" grant critical --ask "${a[@]}"
    assert_failure 1
  done
  run "$HOLD" show critical
  assert_line 'granted: '
  refute_output --partial 'granted_ask'
  # The human's grant answer naming both: each name is granted and carries the ask.
  ask ok "May hc-1 and ar-5 run under the critical hold?" grant human
  run "$HOLD" grant critical --ask ok hc-1 ar-5
  assert_success
  assert_output 'granted: critical for hc-1,ar-5 (ask ok)'
  run "$HOLD" show critical
  assert_line 'granted: hc-1,ar-5'
  assert_line 'granted_ask: hc-1=ok,ar-5=ok'
  run "$HOLD" check critical --no-caller --for ar-5
  assert_success
  # A name granted again under a newer ask takes that ask.
  ask ok2 "May hc-1 run under the critical hold?" grant human
  run "$HOLD" grant critical --ask ok2 hc-1
  assert_success
  run "$HOLD" show critical
  assert_line 'granted: hc-1,ar-5'
  assert_line 'granted_ask: ar-5=ok,hc-1=ok2'
  # A re-set by an agent would hand the hold to a setter whose grants need no ask: refused.
  run "$HOLD" set critical --kind resource --by coordinator "lockdown"
  assert_failure 1
  assert_output --partial 'the human set critical'
  run "$HOLD" show critical
  assert_line 'by: human'
  # A re-set drops the grants and the asks with them.
  "$HOLD" set critical --kind resource --by human --until '+23 hours' "lockdown, reworded"
  run "$HOLD" show critical
  assert_line 'granted: '
  refute_output --partial 'granted_ask'
  # A hold an agent set grants on the caller's word, as before.
  "$HOLD" set chores --kind resource --by agent-7 "parked"
  run "$HOLD" grant chores hc-3
  assert_success
  run "$HOLD" show chores
  assert_line 'granted: hc-3'
  assert_line 'granted_ask: '
}

@test "inside a session, set --kind resource needs --until at most 24h, --by agent-ask too; --by human and a load hold are as before (ar-8461, ar-4665)" {
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set foo --kind resource "x"
  assert_failure 2
  assert_output --partial 'needs --until'
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set foo --kind resource --until released "x"
  assert_failure 2
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set foo --kind resource --until '+25 hours' "x"
  assert_failure 2
  # dispatch and the runners holds default to resource, so they need it too
  for r in dispatch runners runners.box; do
    run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set "$r" "x"
    assert_failure 2
    [ ! -e "$AGENT_HOLD_DIR/$r" ]
  done
  [ ! -e "$AGENT_HOLD_DIR/foo" ]
  [ ! -e "$AGENT_HOLD_DIR/dispatch" ]
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set foo --kind resource --until '+2 hours' "x"
  assert_success
  run "$HOLD" list --kind resource
  assert_output --partial $'foo\t'
  # a live setter sets it again to extend it
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set foo --kind resource --until '+5 hours' "x, longer"
  assert_success
  # once the until passes, list reads it released
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/foo"
  run "$HOLD" list --kind resource
  refute_output --partial $'foo\t'
  run "$HOLD" list --expired
  assert_output --partial $'foo\t'
  # the same set outside a session, a load hold and the human's own are unchanged
  run "$HOLD" set bar --kind resource "x"
  assert_success
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set hot "x"
  assert_success
  # NEGATIVE CONTROL: before ar-4665 --by agent-ask set an open-ended hold from a session, which aged into hold-age
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set human-abc --kind resource --by agent-ask "the human must: x"
  assert_failure 2
  assert_output --partial 'needs --until'
  [ ! -e "$AGENT_HOLD_DIR/human-abc" ]
  run env AGENT_QUEUE_ITEM=ar-1 "$HOLD" set mine --kind resource --by human --until '+2 hours' "x"
  assert_failure 2
  assert_output --partial '--quote'
}

@test "a hold on one resource leaves another free" {
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" check gpu
  assert_success
}

@test "list prints one TSV row per hold" {
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" set gpu --by d "training"
  run "$HOLD" list
  assert_success
  assert_line --partial $'unity-tests\t'
  assert_line --partial $'\td\ttraining'
  [ "${#lines[@]}" -eq 2 ]
}

@test "a hold is load unless --kind says resource (dispatch and the runners holds default to resource), and list --kind filters (ar-2605)" {
  "$HOLD" set unity --by c "96 C"
  "$HOLD" set deskslim-1-ram --by d --kind resource "bad RAM; release after memtest"
  "$HOLD" set dispatch --by g "maintenance"
  "$HOLD" claim mac-desktop --by e "store form"
  # holds written before kinds existed read as the kind set would give them
  printf 'resource: old\nsince: x\nby: f\nroster: \ngranted: \nreason: legacy\n' > "$AGENT_HOLD_DIR/old"
  printf 'resource: dispatch\nsince: x\nby: f\nroster: \ngranted: \nreason: legacy\n' > "$AGENT_HOLD_DIR/dispatch"
  run "$HOLD" show unity
  assert_line 'kind: load'
  run "$HOLD" list --kind load
  assert_success
  assert_line --partial $'old\t'
  assert_line --partial $'unity\t'
  [ "${#lines[@]}" -eq 2 ]
  run "$HOLD" list --kind resource
  assert_line --partial $'deskslim-1-ram\t'
  assert_line --partial $'dispatch\t'
  [ "${#lines[@]}" -eq 2 ]
  run "$HOLD" list --kind claim
  assert_output --partial $'mac-desktop\t'
  [ "${#lines[@]}" -eq 1 ]
  run "$HOLD" list
  [ "${#lines[@]}" -eq 5 ]
  # a re-set writes the kind it is given, so a load hold on a resource once held for RAM is load
  "$HOLD" set deskslim-1-ram --by d "hot"
  run "$HOLD" show deskslim-1-ram
  assert_line 'kind: load'
  # the runners holds stop a workflow, like dispatch: resource with no --kind; a look-alike name is load
  "$HOLD" set runners --by g "maintenance"
  "$HOLD" set runners.box --by g "reboot"
  "$HOLD" set runnersx --by g "hot"
  run "$HOLD" show runners
  assert_line 'kind: resource'
  run "$HOLD" show runners.box
  assert_line 'kind: resource'
  run "$HOLD" show runnersx
  assert_line 'kind: load'
  run "$HOLD" set x --kind heat "why"
  assert_failure 2
  run "$HOLD" list --kind heat
  assert_failure 2
  run "$HOLD" list --kind load extra
  assert_failure 2
}

@test "set refuses a flag with no value instead of looping on it" {
  run timeout 5 "$HOLD" set x --roster
  assert_failure 2
  assert_output --partial '--roster needs a value'
}

@test "release frees the resource and prints the roster for GO" {
  "$HOLD" set unity-tests --by c --roster agent-19,agent-21 "hot"
  run "$HOLD" release unity-tests
  assert_success
  assert_line 'roster: agent-19,agent-21'
  run "$HOLD" check unity-tests
  assert_success
}

@test "set and release both page low: the overseer acts on holds itself" {
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" release unity-tests
  run cat "$NOTIFY_LOG"
  assert_line --index 0 --partial '-p low -i hold:unity-tests -t hold: unity-tests'
  assert_line --index 2 --partial '-p low -t go: unity-tests'
}

@test "release clears the hold's card before it pages the release (ar-5038)" {
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" release unity-tests
  run cat "$NOTIFY_LOG"
  assert_line --index 1 'clear -i hold:unity-tests'
}

@test "release of a resource that is not held fails" {
  run "$HOLD" release unity-tests
  assert_failure 1
}

@test "set without a reason is refused" {
  run "$HOLD" set unity-tests
  assert_failure 2
  [ ! -e "$AGENT_HOLD_DIR/unity-tests" ]
}

@test "a resource name cannot escape the hold dir" {
  run "$HOLD" set ../escape "x"
  assert_failure 2
  run "$HOLD" check ../escape
  assert_failure 2
  [ ! -e "$HOME/.agent/escape" ]
}

# A grant is GO as state. Caller identity is callers: the Claude session id, the tmux window,
# here (no TMUX in the sandbox) the working directory's basename.
as_session() { mkdir -p "$SANDBOX/$1" && cd "$SANDBOX/$1"; }

@test "grant on a resource that is not held fails" {
  run "$HOLD" grant unity agent-1
  assert_failure 1
  assert_output --partial 'not held'
}

@test "a granted session passes check; an ungranted one is still held" {
  "$HOLD" set unity --by shepherd "hot"
  run "$HOLD" grant unity agent-1
  assert_success
  as_session agent-1
  run "$HOLD" check unity
  assert_success
  as_session agent-2
  run "$HOLD" check unity
  assert_failure 1
}

@test "a grant matches a whole session name, not a prefix" {
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity agent-1
  as_session agent-11
  run "$HOLD" check unity
  assert_failure 1
}

@test "grants merge across calls without duplicates" {
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity agent-1 agent-2
  "$HOLD" grant unity agent-2 agent-3
  run "$HOLD" show unity
  assert_output --partial 'granted: agent-1,agent-2,agent-3'
  run "$HOLD" list
  assert_output --partial '(granted: agent-1,agent-2,agent-3)'
}

@test "a fresh set drops every earlier grant" {
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity agent-1
  "$HOLD" set unity --by shepherd "hot again"
  as_session agent-1
  run "$HOLD" check unity
  assert_failure 1
}

@test "a re-set keeps since, so hold-age ages the hold from its first set; a release starts it afresh (ar-5236)" {
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  first="$(date -d '-3 days' +%Y-%m-%dT%H:%M:%S%z)"
  sed -i "s/^since: .*/since: $first/" "$AGENT_HOLD_DIR/critical"
  "$HOLD" set critical --kind resource --by coordinator "lockdown, reworded"
  run "$HOLD" show critical
  assert_output --partial "since: $first"
  assert_output --partial 'reason: lockdown, reworded'
  run "$HOLD" aged
  assert_failure 1
  assert_output --partial 'critical: held'
  "$HOLD" release critical
  "$HOLD" set critical --kind resource --by coordinator "lockdown again"
  run "$HOLD" show critical
  refute_output --partial "since: $first"
}

@test "a re-set as another kind, or over a since no date reads, starts since afresh" {
  "$HOLD" set unity --by fleet-pace "hot"
  sed -i 's/^since: .*/since: 2026-11-01T00:00:00-0800/' "$AGENT_HOLD_DIR/unity"
  "$HOLD" set unity --kind resource --by human --until '+23 hours' "maintenance"
  run "$HOLD" show unity
  refute_output --partial 'since: 2026-11-01T00:00:00-0800'
  sed -i 's/^since: .*/since: /' "$AGENT_HOLD_DIR/unity"
  "$HOLD" set unity --kind resource --by human --until '+23 hours' "maintenance, longer"
  run "$HOLD" show unity
  assert_output --regexp 'since: [0-9]{4}-'
}

@test "a set over a claim starts its own since, not the claim's" {
  "$HOLD" claim mac-desktop --by agent-1 "store forms"
  sed -i 's/^since: .*/since: 2026-11-01T00:00:00-0800/' "$AGENT_HOLD_DIR/mac-desktop"
  "$HOLD" set mac-desktop --kind resource --by human --until '+23 hours' "maintenance"
  run "$HOLD" show mac-desktop
  refute_output --partial 'since: 2026-11-01T00:00:00-0800'
}

@test "grant takes row, epic and plan ids and keeps since; a name with a space is refused (ar-5236)" {
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  sed -i 's/^since: .*/since: 2026-11-20T16:10:54-0800/' "$AGENT_HOLD_DIR/critical"
  run "$HOLD" grant critical hc-952 ar-4938 pasted-content-id-9f60-we-optimized-rossum
  assert_success
  run "$HOLD" show critical
  assert_output --partial 'since: 2026-11-20T16:10:54-0800'
  assert_output --partial 'granted: hc-952,ar-4938,pasted-content-id-9f60-we-optimized-rossum'
  run "$HOLD" grant critical 'hc-953 hc-954'
  assert_failure 2
  assert_output --partial 'no comma, space or ='
  # A row id is no session: a caller is still held unless it is granted by a name of its own.
  as_session agent-1
  run "$HOLD" check critical
  assert_failure 1
}

@test "check --for passes on a granted row, epic or plan and names each; ungranted ids and --no-caller stay held" {
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  "$HOLD" grant critical hc-1 ar-5235 plan-x
  run "$HOLD" check critical --no-caller --for hc-2 plan-x hc-1
  assert_success
  assert_output --partial 'granted: critical for hc-1 plan-x'
  run "$HOLD" check critical --no-caller --for hc-2 ar-9
  assert_failure 1
  # --no-caller: a granted session id is not asked about, only the ids named.
  as_session agent-1
  "$HOLD" grant critical agent-1
  run "$HOLD" check critical --no-caller --for hc-2
  assert_failure 1
  run "$HOLD" check critical
  assert_success
}

@test "grants prints the names the hold in force grants, one a line, and nothing for a free, grant-free or expired hold (ar-7706)" {
  run "$HOLD" grants critical
  assert_success
  assert_output ''
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  run "$HOLD" grants critical
  assert_success
  assert_output ''
  "$HOLD" grant critical hc-1 plan-x
  run "$HOLD" grants critical
  assert_success
  assert_output $'hc-1\nplan-x'
  # An until in the past: check reads it released, so it grants nothing either.
  sed -i '/^until: /d' "$AGENT_HOLD_DIR/critical"; echo 'until: 2000-01-01T00:00:00+0000' >> "$AGENT_HOLD_DIR/critical"
  run "$HOLD" check critical --no-caller
  assert_success
  run "$HOLD" grants critical
  assert_output ''
  run "$HOLD" grants
  assert_failure 2
  run "$HOLD" grants ../x
  assert_failure
  # The help names the verb, and it reaches the aged block a line count once cut off.
  run "$HOLD" help
  assert_output --partial 'agent-hold grants <resource>'
  assert_output --partial 'agent-hold aged'
}

# A tmux pane, faked: the stub answers display-message only when asked of $STUB_PANE, so a
# caller that asks without -t "$TMUX_PANE" gets no name.
in_pane() { # <session> <window index> <windows in the session>
  export TMUX="$SANDBOX/tmp/hub,1,0" TMUX_PANE=%5 STUB_PANE=%5 STUB_S="$1" STUB_W="$2" STUB_N="$3"
}
tmux_stub() {
  tmux_script <<'STUB'
[ "$1 $2 $3" = "display-message -p -t" ] && [ "$4" = "$STUB_PANE" ] || exit 1
printf '%s\t%s\t%s\n' "$STUB_S" "$STUB_W" "$STUB_N"
STUB
}

@test "a grant names one window of a many-window session; its bare name matches none of them (ar-2836)" {
  tmux_stub
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity hub/dotfiles:3 dotfiles:2
  in_pane dotfiles 3 4
  run "$HOLD" check unity
  assert_success
  assert_output 'granted: unity for hub/dotfiles:3'
  in_pane dotfiles 2 4
  run "$HOLD" check unity
  assert_success
  in_pane dotfiles 1 4
  run "$HOLD" check unity
  assert_failure 1
  # the session's bare name used to let every window through
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity dotfiles
  in_pane dotfiles 3 4
  run "$HOLD" check unity
  assert_failure 1
  # a one-window session still answers to its bare name
  "$HOLD" grant unity agent-1
  in_pane agent-1 1 1
  run "$HOLD" check unity
  assert_success
}

@test "a grant to a Claude session id lets that session through, wherever it runs" {
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity 0d1e-aaaa
  as_session somewhere
  run env CLAUDE_CODE_SESSION_ID=0d1e-aaaa "$HOLD" check unity
  assert_success
  run env CLAUDE_CODE_SESSION_ID=0d1e-bbbb "$HOLD" check unity
  assert_failure 1
}

@test "check --no-caller asks as no session: the asker's grant and claim do not count" {
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity 0d1e-aaaa
  run env CLAUDE_CODE_SESSION_ID=0d1e-aaaa "$HOLD" check unity --no-caller
  assert_failure 1
  "$HOLD" release unity
  CLAUDE_CODE_SESSION_ID=0d1e-aaaa "$HOLD" claim mac-desktop "store form"
  run env CLAUDE_CODE_SESSION_ID=0d1e-aaaa "$HOLD" check mac-desktop --no-caller
  assert_failure 1
  run env CLAUDE_CODE_SESSION_ID=0d1e-aaaa "$HOLD" check mac-desktop
  assert_success
  run "$HOLD" check mac-desktop --as-me
  assert_failure 2
}

@test "a caller with TMUX but no TMUX_PANE has no tmux names: it never answers for the client's window" {
  tmux_stub
  in_pane dotfiles 3 4
  unset TMUX_PANE
  "$HOLD" set unity --by shepherd "hot"
  "$HOLD" grant unity hub/dotfiles:3
  as_session dotfiles-agent-18
  run "$HOLD" check unity
  assert_failure 1
  "$HOLD" claim mac-desktop "store form"
  grep -qx 'by: dotfiles-agent-18' "$AGENT_HOLD_DIR/mac-desktop"
}

@test "a claim made in a pane records its target and session id; the window keeps it after a renumber" {
  tmux_stub
  in_pane dotfiles 3 4
  CLAUDE_CODE_SESSION_ID=s-x "$HOLD" claim mac-desktop "store form"
  grep -qx 'by: hub/dotfiles:3' "$AGENT_HOLD_DIR/mac-desktop"
  grep -qx 'sid: s-x' "$AGENT_HOLD_DIR/mac-desktop"
  # another window of the same session is another caller
  in_pane dotfiles 2 4
  run env CLAUDE_CODE_SESSION_ID=s-y "$HOLD" check mac-desktop
  assert_failure 1
  run env CLAUDE_CODE_SESSION_ID=s-y "$HOLD" claim mac-desktop "screenshots"
  assert_failure 1
  # window 1 closed: the holder is now window 2, and its session id says it is still the holder
  run env CLAUDE_CODE_SESSION_ID=s-x "$HOLD" check mac-desktop
  assert_success
  run env CLAUDE_CODE_SESSION_ID=s-x "$HOLD" claim mac-desktop "store form, page 2"
  assert_output 'claimed: mac-desktop (refreshed)'
  grep -qx 'by: hub/dotfiles:2' "$AGENT_HOLD_DIR/mac-desktop"
  # a claim for a name given by --by is that name's, so it records no session id
  "$HOLD" release mac-desktop
  CLAUDE_CODE_SESSION_ID=s-x "$HOLD" claim mac-desktop --by agent-6 "for agent-6"
  run grep -c '^sid:' "$AGENT_HOLD_DIR/mac-desktop"
  assert_output 0
}

@test "claim: a second session is refused, the holder's check passes, release frees it" {
  run "$HOLD" claim mac-desktop --by agent-6 "store-console sign-in"
  assert_success
  assert_output 'claimed: mac-desktop'
  run "$HOLD" claim mac-desktop --by agent-9 "screenshots"
  assert_failure 1
  assert_output --partial 'busy: mac-desktop'
  assert_output --partial 'by agent-6 (other): store-console sign-in'
  run "$HOLD" check mac-desktop
  assert_failure 1
  run env TMUX= bash -c "cd \"\$(mktemp -d)\" && mkdir agent-6 && cd agent-6 && \"$HOLD\" check mac-desktop"
  assert_success
  run "$HOLD" claim mac-desktop --by agent-6 "store-console upload"
  assert_success
  assert_output 'claimed: mac-desktop (refreshed)'
  "$HOLD" release mac-desktop --by agent-6
  run "$HOLD" claim mac-desktop --by agent-9 "screenshots"
  assert_success
}

@test "desks lists the agent machine's desktop, the one resource sessions take one at a time (ar-11679)" {
  run "$HOLD" desks
  assert_success; assert_output 'mac-desktop'
}

@test "release frees a claim only for its holder; --force frees one whose holder is gone (ar-751)" {
  "$HOLD" claim mac-desktop --by agent-42 "store form"
  # another session, by its own names or another --by, is refused and the claim stays
  run "$HOLD" release mac-desktop
  assert_failure 1
  assert_output --partial 'claimed by agent-42'
  refute_output --partial -- '--by agent-42'
  run "$HOLD" release mac-desktop --by agent-9
  assert_failure 1
  grep -qx 'by: agent-42' "$AGENT_HOLD_DIR/mac-desktop"
  run "$HOLD" release mac-desktop --by
  assert_failure 2
  run "$HOLD" release mac-desktop --by ' '
  assert_failure 2
  # its holder releases it
  run "$HOLD" release mac-desktop --by agent-42
  assert_success
  [ ! -e "$AGENT_HOLD_DIR/mac-desktop" ]
  # a claim taken in a pane: another window is refused, and the holder's session id releases it
  # from wherever its window moved
  tmux_stub
  in_pane dotfiles 3 4
  CLAUDE_CODE_SESSION_ID=s-x "$HOLD" claim mac-desktop "screenshots"
  in_pane dotfiles 2 4
  run env CLAUDE_CODE_SESSION_ID=s-y "$HOLD" release mac-desktop
  assert_failure 1
  run env CLAUDE_CODE_SESSION_ID=s-x "$HOLD" release mac-desktop
  assert_success
  # --by takes the session id too, and the audit names who it was released as
  CLAUDE_CODE_SESSION_ID=s-x "$HOLD" claim mac-desktop "screenshots"
  run "$HOLD" release mac-desktop --by s-x
  assert_success
  grep -F 'released as s-x' "$HOME/.agent/audit/actions.jsonl"
  unset TMUX TMUX_PANE
  # a holder gone: --force frees it
  "$HOLD" claim mac-desktop --by agent-42 "store form"
  run "$HOLD" release mac-desktop --force
  assert_success
  [ ! -e "$AGENT_HOLD_DIR/mac-desktop" ]
  grep -F 'forced over agent-42' "$HOME/.agent/audit/actions.jsonl"
  # a claim past its until is over, so anyone releases it with no --force
  "$HOLD" claim mac-desktop --by agent-42 "store form"
  echo "until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)" >> "$AGENT_HOLD_DIR/mac-desktop"
  run "$HOLD" release mac-desktop
  assert_success
  [ ! -e "$AGENT_HOLD_DIR/mac-desktop" ]
  # Negative control: a hold that is not a claim is still released by anyone.
  "$HOLD" set unity-tests --by d "96 C"
  run "$HOLD" release unity-tests
  assert_success
}

@test "claim --class records why the desktop is needed; busy names the holder's class and says when the caller outranks it" {
  run "$HOLD" classes
  assert_success
  [ "$(cut -f1 <<<"$output" | paste -sd' ')" = "auth legal release listing other" ]
  run "$HOLD" claim mac-desktop --by agent-6 --class nope "x"
  assert_failure 2
  assert_output --partial "unknown class 'nope'"
  [ ! -e "$AGENT_HOLD_DIR/mac-desktop" ]
  "$HOLD" claim mac-desktop --by agent-6 --class listing "screenshots"
  grep -qx 'class: listing' "$AGENT_HOLD_DIR/mac-desktop"
  run "$HOLD" list
  assert_output --partial $'agent-6\t[listing] screenshots'
  # A better class is told it goes next; it does not take the claim.
  run "$HOLD" claim mac-desktop --by agent-9 --class legal "xbox sign-up"
  assert_failure 1
  assert_output --partial 'by agent-6 (listing): screenshots (you outrank it'
  grep -qx 'by: agent-6' "$AGENT_HOLD_DIR/mac-desktop"
  # The same or a worse class hears only busy.
  run "$HOLD" claim mac-desktop --by agent-9 "explore"
  assert_failure 1
  refute_output --partial 'outrank'
  # A refresh with no --class keeps the class.
  "$HOLD" claim mac-desktop --by agent-6 "more screenshots"
  grep -qx 'class: listing' "$AGENT_HOLD_DIR/mac-desktop"
  # A class the table no longer has ranks last, with no shell error.
  sed -i 's/^class: .*/class: gone/' "$AGENT_HOLD_DIR/mac-desktop"
  run --separate-stderr "$HOLD" claim mac-desktop --by agent-9 --class auth "2fa"
  assert_failure 1
  [[ "$stderr" == *"(gone): more screenshots (you outrank it"* ]]
  [[ "$stderr" != *"integer"* ]]
  "$HOLD" release mac-desktop --by agent-6
  "$HOLD" claim mac-desktop --by agent-9 "explore"
  grep -qx 'class: other' "$AGENT_HOLD_DIR/mac-desktop"
  # A flag with no value is a usage error, not a hang.
  run timeout 5 "$HOLD" claim mac-desktop --class
  assert_failure 2
  run timeout 5 "$HOLD" claim mac-desktop --by
  assert_failure 2
}

@test "claim never replaces a set hold, and a set hold's owner is not let through by check" {
  "$HOLD" set unity-tests --by binks "hot"
  run "$HOLD" claim unity-tests --by agent-6 "mine"
  assert_failure 1
  # Past its until the hold is over: the claim releases it, then takes the resource.
  "$HOLD" set unity-tests --by binks --until '+1 hour' "hot"
  sed -i "s/^until: .*/until: $(date -d '-1 minute' +%Y-%m-%dT%H:%M:%S%z)/" "$AGENT_HOLD_DIR/unity-tests"
  run "$HOLD" claim unity-tests --by agent-6 "mine"
  assert_success
  assert_output 'claimed: unity-tests'
  run "$HOLD" show unity-tests
  assert_line 'kind: claim'
  assert_line 'by: agent-6'
  "$HOLD" release unity-tests --by agent-6
  "$HOLD" set unity-tests --by binks "hot"
  run env TMUX= bash -c "cd \"\$(mktemp -d)\" && mkdir binks && cd binks && \"$HOLD\" check unity-tests"
  assert_failure 1
}

# lower: a fake /proc with one cgroup file per pid; the sandbox's systemctl stub logs each
# call to calls.log.
lower_setup() {
  export AGENT_HOLD_PROC="$SANDBOX/proc"
  local u="/user.slice/user-$(id -u).slice/user@$(id -u).service"
  fake_pid 101 "$u/session.slice/tmux-spawn-aaa.scope"
  fake_pid 102 "$u/session.slice/tmux-spawn-aaa.scope"
  fake_pid 103 "$u/app.slice/agentctl@sentinel.service"
  fake_pid 104 "$u/session.slice/kitty-9327-0.scope"
  fake_pid 105 "/system.slice/docker.service"
  fake_pid 106 "$u/session.slice/tmux-spawn-bbb.scope/run-r1.scope"
  fake_pid self "$u/session.slice/tmux-spawn-me.scope"
  fake_pid 107 "$u/session.slice/tmux-spawn-me.scope"
}
fake_pid() { mkdir -p "$AGENT_HOLD_PROC/$1"; printf '0::%s\n' "$2" > "$AGENT_HOLD_PROC/$1/cgroup"; }
systemctl_calls() { grep '^systemctl ' "$NOTES_FIXTURE/calls.log" 2>/dev/null | sed 's/^systemctl //'; }

@test "lower sets CPUWeight=1 once per unit and records it on the hold" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 101 102 103
  assert_success
  assert_line 'lowered: tmux-spawn-aaa.scope (pid 101)'
  assert_line 'lowered: tmux-spawn-aaa.scope (pid 102, already)'
  run systemctl_calls
  assert_output $'--user set-property --runtime tmux-spawn-aaa.scope CPUWeight=1\n--user set-property --runtime agentctl@sentinel.service CPUWeight=1'
  run "$HOLD" show unity-tests
  assert_line 'lowered: tmux-spawn-aaa.scope,agentctl@sentinel.service'
}

@test "lower leaves a desktop scope, a system unit, its own pane and a gone pid alone" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 104 105 107 999 101
  assert_failure 1
  assert_output --partial 'kitty-9327-0.scope, not a tmux pane'
  assert_output --partial 'pid 105 is not under this user'
  assert_output --partial 'pid 107 is in this pane'
  assert_output --partial 'no process 999'
  run systemctl_calls
  assert_output '--user set-property --runtime tmux-spawn-aaa.scope CPUWeight=1'
}

@test "lower finds the pane scope around a nested scope" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 106
  assert_success
  assert_line 'lowered: tmux-spawn-bbb.scope (pid 106)'
}

@test "lower takes each agent scope under a pane's pid too, once, and never its own" {
  lower_setup
  local u="/user.slice/user-$(id -u).slice/user@$(id -u).service"
  fake_pid 201 "$u/app.slice/agent-dotfiles--201.scope"
  fake_pid 202 "$u/app.slice/agent-dotfiles--201.scope"
  fake_pid 203 "$u/session.slice/kitty-9327-0.scope"
  fake_pid 204 "$u/session.slice/tmux-spawn-me.scope"
  mkdir -p "$AGENT_HOLD_PROC/101/task/101" "$AGENT_HOLD_PROC/201/task/201"
  printf '201 203 204 ' > "$AGENT_HOLD_PROC/101/task/101/children"
  printf '202 ' > "$AGENT_HOLD_PROC/201/task/201/children"
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 101
  assert_success
  assert_line 'lowered: tmux-spawn-aaa.scope (pid 101)'
  assert_line 'lowered: agent-dotfiles--201.scope (pid 201, under 101)'
  run systemctl_calls
  assert_output $'--user set-property --runtime tmux-spawn-aaa.scope CPUWeight=1\n--user set-property --runtime agent-dotfiles--201.scope CPUWeight=1'
  run "$HOLD" show unity-tests
  assert_line 'lowered: tmux-spawn-aaa.scope,agent-dotfiles--201.scope'
}

@test "lower skips the caller's own agent scope under a pane it lowers" {
  lower_setup
  local u="/user.slice/user-$(id -u).slice/user@$(id -u).service"
  fake_pid 201 "$u/app.slice/agent-dotfiles--201.scope"
  fake_pid self "$u/app.slice/agent-dotfiles--201.scope"
  mkdir -p "$AGENT_HOLD_PROC/101/task/101"
  printf '201 ' > "$AGENT_HOLD_PROC/101/task/101/children"
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 101
  assert_success
  run systemctl_calls
  assert_output '--user set-property --runtime tmux-spawn-aaa.scope CPUWeight=1'
}

@test "a scope systemctl refuses comes off the record, so a re-run tries it again" {
  lower_setup
  local u="/user.slice/user-$(id -u).slice/user@$(id -u).service"
  fake_pid 201 "$u/app.slice/agent-dotfiles--201.scope"
  mkdir -p "$AGENT_HOLD_PROC/101/task/101"
  printf '201 ' > "$AGENT_HOLD_PROC/101/task/101/children"
  "$HOLD" set unity-tests --by c "hot"
  local real="$SANDBOX/bin/systemctl.real"
  cp "$SANDBOX/bin/systemctl" "$real"
  printf '#!/usr/bin/env bash\ncase "$*" in *agent-dotfiles*) exit 1 ;; esac\nexec "%s" "$@"\n' "$real" > "$SANDBOX/bin/systemctl"
  run "$HOLD" lower unity-tests 101
  assert_failure 1
  assert_output --partial 'could not set CPUWeight on agent-dotfiles--201.scope'
  run "$HOLD" show unity-tests
  assert_line 'lowered: tmux-spawn-aaa.scope'
  cp "$real" "$SANDBOX/bin/systemctl"
  run "$HOLD" lower unity-tests 101
  assert_success
  assert_line 'lowered: agent-dotfiles--201.scope (pid 201, under 101)'
}

@test "a pane pid with no children lowers only its own scope (negative control)" {
  lower_setup
  local u="/user.slice/user-$(id -u).slice/user@$(id -u).service"
  fake_pid 201 "$u/app.slice/agent-dotfiles--201.scope"
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests 101
  assert_success
  run systemctl_calls
  assert_output '--user set-property --runtime tmux-spawn-aaa.scope CPUWeight=1'
}

@test "a usage error outranks a refused pid in the exit code" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  run "$HOLD" lower unity-tests abc 999
  assert_failure 2
}

@test "lower refuses a claim, whose refresh would drop the record" {
  lower_setup
  "$HOLD" claim mac-desktop --by agent-6 "mine"
  run "$HOLD" lower mac-desktop 101
  assert_failure 2
  assert_output --partial 'is a claim'
}

@test "lower needs a hold to record on, so release can undo it" {
  lower_setup
  run "$HOLD" lower unity-tests 101
  assert_failure 1
  assert_output --partial 'is not held'
  run systemctl_calls
  assert_output ''
}

@test "a re-set keeps the lowered units, and release restores each one" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" lower unity-tests 101 103
  "$HOLD" set unity-tests --by c "hotter"
  run "$HOLD" show unity-tests
  assert_line 'lowered: tmux-spawn-aaa.scope,agentctl@sentinel.service'
  run "$HOLD" release unity-tests
  assert_success
  assert_line 'restored: tmux-spawn-aaa.scope'
  assert_line 'restored: agentctl@sentinel.service'
  run systemctl_calls
  assert_line -- '--user set-property --runtime tmux-spawn-aaa.scope CPUWeight='
  assert_line -- '--user set-property --runtime agentctl@sentinel.service CPUWeight='
}

@test "release skips a lowered unit whose pane is gone and frees the hold" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" lower unity-tests 101
  printf '#!/usr/bin/env bash\ncase "$*" in *LoadState*) echo not-found ;; *) exit 1 ;; esac\n' > "$SANDBOX/bin/systemctl"
  run "$HOLD" release unity-tests
  assert_success
  assert_line 'gone: tmux-spawn-aaa.scope'
  run "$HOLD" check unity-tests
  assert_success
}

@test "release keeps the hold and the record when a live unit cannot be restored" {
  lower_setup
  "$HOLD" set unity-tests --by c "hot"
  "$HOLD" lower unity-tests 101 103
  printf '#!/usr/bin/env bash\ncase "$*" in *LoadState*) echo loaded ;; *agentctl*) exit 0 ;; *) exit 1 ;; esac\n' > "$SANDBOX/bin/systemctl"
  run "$HOLD" release unity-tests
  assert_failure 1
  assert_line 'restored: agentctl@sentinel.service'
  assert_output --partial 'could not restore tmux-spawn-aaa.scope'
  run "$HOLD" show unity-tests
  assert_line 'lowered: tmux-spawn-aaa.scope'
}

@test "set, grant and release each write one audit line; a caller that records it writes none" {
  run "$HOLD" set unity-tests --by coordinator "96 C"
  assert_success
  run "$HOLD" grant unity-tests agent-2
  assert_success
  run "$HOLD" release unity-tests
  assert_success
  log="$HOME/.agent/audit/actions.jsonl"
  run jq -rc '[.actor, .action, .target, .outcome, .via, .to] | @tsv' "$log"
  assert_line --index 0 $'coordinator\thold.placed\tunity-tests\tok\tcli\t96 C'
  assert_line --index 1 --partial $'hold.granted\tunity-tests\tok\tcli\tagent-2'
  assert_line --index 2 --partial $'hold.released\tunity-tests\tok\tcli\twas: 96 C'
  # hub_core's System runner sets AGENT_AUDITED to its own pid, the tool's parent: here the
  # bash that starts it (the trailing exit keeps bash from exec-ing the tool in its place).
  run bash -c 'AGENT_AUDITED=$$ "$0" set unity-tests --by web x; exit $?' "$HOLD"
  assert_success
  run wc -l < "$log"
  assert_output 3
}

@test "release wakes a dispatch kick; set and a refused release do not (dispatch-event-wake)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  "$HOLD" set dispatch --by c "hot"
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a hold wrote a wake"
  run "$HOLD" release nothing-held
  assert_failure 1
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a release of nothing wrote a wake"
  "$HOLD" release dispatch
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "a lifted hold wrote no wake"
  grep -q 'agent-hold release dispatch' "$FLEET_DISPATCH_DIR/.wake"
  # A kick starts queued items only, so the release starts a promote of the ready rows too.
  [ -e "$HOME/.local/state/notes/board.changed" ] || fail "a lifted hold woke no promote"
}

# 2026-12-28: an unpause on the workstation woke only the workstation, whose kick skips itself off the lease holder.
@test "a release off the lease holder pushes it, then has the holder pull it; one on the holder, or outside the store, does not" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch" FLEET_HOST=wk
  local runs="$SANDBOX/systemd-run.log"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$runs" > "$SANDBOX/bin/systemd-run"
  printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/systemd-run" "$SANDBOX/bin/store-sync"
  : > "$runs"
  # Negative control: on the holder the release's own wake is the kick's.
  "$HOLD" set dispatch --by c "hot"
  "$HOLD" release dispatch
  [ ! -s "$runs" ] || fail "a release on the holder went over ssh: $(cat "$runs")"
  export FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=hub
  AGENT_HOLD_DIR="$SANDBOX/elsewhere" "$HOLD" set dispatch --by c "hot"
  AGENT_HOLD_DIR="$SANDBOX/elsewhere" "$HOLD" release dispatch
  "$HOLD" set dispatch --by c "hot"
  [ ! -s "$runs" ] || fail "a set, or holds outside the store, reached the holder: $(cat "$runs")"
  "$HOLD" release dispatch
  run cat "$runs"
  assert_output --regexp '^--user --quiet --collect --no-block -p RuntimeMaxSec=900 bash -c .*dispatch_release_push .* dispatch-release .*/dispatch-wake.sh hub '
}

@test "the holder is asked to pull a release only once origin holds it, though the sync exits 0 either way" {
  local store="$SANDBOX/rel" calls="$SANDBOX/host-run.log"
  git init -q --bare "$SANDBOX/rel.git"
  git init -q "$store"
  git -C "$store" remote add origin "$SANDBOX/rel.git"
  mkdir -p "$store/holds"; echo hot > "$store/holds/dispatch"
  git -C "$store" add -A
  git -C "$store" -c user.name=t -c user.email=t@t commit -qm held
  git -C "$store" push -qu origin HEAD
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$calls" > "$SANDBOX/bin/fleet-host-run"
  printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/fleet-host-run" "$SANDBOX/bin/store-sync"
  rm "$store/holds/dispatch"
  # A sync that left its write to another: exit 0, nothing pushed.
  run bash -c '. "$1"; dispatch_release_push hub "$2"' _ "$REPO_ROOT/.local/lib/dispatch-wake.sh" "$store"
  assert_failure
  assert_output --partial 'hub was not asked to pull'
  [ ! -e "$calls" ] || fail "the holder pulled before the push: $(cat "$calls")"
  printf '#!/bin/sh\ncd "%s" && git -c user.name=t -c user.email=t@t commit -qam lifted && git push -q\n' "$store" > "$SANDBOX/bin/store-sync"
  run bash -c '. "$1"; dispatch_release_push hub "$2"' _ "$REPO_ROOT/.local/lib/dispatch-wake.sh" "$store"
  assert_success
  run cat "$calls"
  assert_output --regexp '^hub bash -c .*store-sync --store agent fresh'
}

# A session a hold stops requeues its item behind it (agent-land's hold gate) and posts no grant ask, so release has none
# to settle: settle_grant_asks went with plan pasted-content-id-d0ae-no-rustling-anchor P4. Before it, release answered
# or cancelled every grant-shaped ask naming the hold (ar-6045, ar-10142).
@test "release calls no agent-ask: a hold's end answers and cancels no ask" {
  unset CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/ask.calls"\n' "$SANDBOX" > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  rm -f "$SANDBOX/ask.calls"
  run "$HOLD" release critical < /dev/null
  assert_success
  assert_line 'released: critical'
  refute_output --partial 'answered grant'
  [ ! -e "$SANDBOX/ask.calls" ] || fail "release called agent-ask: $(cat "$SANDBOX/ask.calls")"
}

@test "set --scope keeps repos and paths; scopes lists them; covers fails on a scoped path unless granted, and refuses a bad scope (ar-4187)" {
  run "$HOLD" set critical --kind resource --by coordinator --scope 'home-config:./apps/ci-runner-governor/, dotfiles' "lockdown"
  assert_success
  grep -qx 'scope: home-config:apps/ci-runner-governor,dotfiles' "$AGENT_HOLD_DIR/critical"
  run "$HOLD" scopes
  assert_success
  assert_output "$(printf 'critical\thome-config\tapps/ci-runner-governor\t\ncritical\tdotfiles\t-\t')"
  run "$HOLD" covers Home-Config --for ucp-2881 <<<"apps/ci-runner-governor/main.go"
  assert_failure 1
  assert_output --partial 'held: critical since'
  assert_output --partial '(scope home-config:apps/ci-runner-governor covers apps/ci-runner-governor/main.go)'
  run "$HOLD" covers home-config <<<"apps/ci-runner-governor-two/x"
  assert_success
  run "$HOLD" covers dotfiles <<<"anything/at/all"
  assert_failure 1
  run "$HOLD" covers other <<<"apps/ci-runner-governor/x"
  assert_success
  "$HOLD" grant critical ucp-2881
  run "$HOLD" covers home-config --for ar-1 ucp-2881 <<<"Apps/CI-Runner-Governor"
  assert_success
  # A whole-repo scope stays whole once a grant fills the last column.
  run "$HOLD" covers dotfiles --for ucp-2881 <<<"anything/at/all"
  assert_success
  run "$HOLD" covers dotfiles --for ar-1 <<<"anything/at/all"
  assert_failure 1
  assert_output --partial '(scope dotfiles covers anything/at/all)'
  run "$HOLD" set x --scope 'a:../b' "r"
  assert_failure 2
  run "$HOLD" set x --scope 'bad/name' "r"
  assert_failure 2
  run "$HOLD" set x --scope 'repo:' "r"
  assert_failure 2
  # A re-set with no --scope drops it, as it drops the roster.
  "$HOLD" set critical --kind resource --by coordinator "lockdown"
  run "$HOLD" scopes
  assert_output ''
}

@test "set takes no --ask, and a hold an older set --ask wrote releases answering no ask (ar-8575)" {
  run --separate-stderr "$HOLD" set x --ask y "reason"
  assert_failure 2
  [[ "$stderr" == *'unknown flag --ask'* ]]
  [ ! -e "$AGENT_HOLD_DIR/x" ]
  # A hold an older set --ask wrote still releases, and answers no ask.
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/ask.log"\n' "$SANDBOX" > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  export AGENT_ASK="$SANDBOX/bin/agent-ask"
  "$HOLD" set human-Ab12Cd --kind resource --by agent-ask "the human must: plug in the drive"
  echo 'ask: Ab12Cd' >> "$AGENT_HOLD_DIR/human-Ab12Cd"
  run "$HOLD" release human-Ab12Cd
  assert_success
  assert_line 'released: human-Ab12Cd'
  [ ! -e "$AGENT_HOLD_DIR/human-Ab12Cd" ]
  refute grep -q '^released' "$SANDBOX/ask.log"
}

# -- groups: agent-hold set|release|show fleet (kblab fleet hold, release, show) --

# group_fleet <host>...: a roster of these peers, each a store of its own under $SANDBOX/peers that a `sync` call
# copies this one into, as store-sync does. A name in $SANDBOX/down does not answer; one in $SANDBOX/late never syncs.
group_fleet() {
  export PEERS="$*" GROUP_SBX="$SANDBOX" FLEET_HOSTS_LIB="$SANDBOX/fleet-hosts.sh" HOLD
  : > "$SANDBOX/calls"; : > "$SANDBOX/down"; : > "$SANDBOX/late"
  rm -f "$SANDBOX/bin/store-sync" "$SANDBOX/bin/ask-resume"
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "%s"\n[ "$1" != fresh ] || [ ! -e "%s" ] || exit 1\n' \
    "$SANDBOX/calls" "$SANDBOX/offline" > "$SANDBOX/bin/store-sync"
  printf '#!/usr/bin/env bash\necho "ask-resume $*" >> "%s"\n[ ! -e "%s" ]\n' "$SANDBOX/calls" "$SANDBOX/noresume" > "$SANDBOX/bin/ask-resume"
  chmod +x "$SANDBOX/bin/store-sync" "$SANDBOX/bin/ask-resume"
  cat > "$FLEET_HOSTS_LIB" <<'EOF'
FLEET_HOST=here
fleet_hosts() { echo roster; }
fleet_peers() { [ -z "$PEERS" ] || printf '%s\n' $PEERS; }
fleet_host_run() {
  local h=$1; shift
  ! grep -qx "$h" "$GROUP_SBX/down" || return 255
  local how=$5 root="$GROUP_SBX/peers/$h"
  mkdir -p "$root"
  if [ "$how" = sync ] && ! grep -qx "$h" "$GROUP_SBX/late"; then rm -rf "$root"; cp -r "$AGENT_HOLD_DIR" "$root"; fi
  AGENT_HOLD_DIR="$root" "$HOLD" list
}
EOF
}

@test "set fleet holds each member and release fleet ends them, every machine confirmed" {
  group_fleet peer1 peer2
  run "$HOLD" set fleet --by human --until released "paused until I confirm"
  assert_success
  assert_line --regexp '^here +held: dispatch promote runners$'
  assert_line --regexp '^peer1 +held: dispatch promote runners$'
  assert_line --regexp '^peer2 +held: dispatch promote runners$'
  run grep -h '^reason:' "$AGENT_HOLD_DIR"/{dispatch,runners,promote}
  assert_output "$(printf 'reason: paused until I confirm\n%.0s' 1 2 3)"
  run "$HOLD" check land
  assert_success
  run "$HOLD" show fleet
  assert_success
  assert_line --regexp '^peer2 +held: dispatch promote runners$'
  run "$HOLD" release fleet --by human
  assert_success
  assert_line --regexp '^here +released$'
  assert_line --regexp '^peer2 +released$'
  # The answers given while held are picked up, once for the whole group.
  run grep -c 'ask-resume --all' "$SANDBOX/calls"
  assert_output 1
  # Nothing held is no error, so a second release tries again what the first could not resume.
  touch "$SANDBOX/noresume"
  run "$HOLD" release fleet --by human
  assert_failure 1
  assert_output --partial 'did not resume'
}

@test "set fleet keeps the human's standing hold with its grants, and sets one with an end again" {
  group_fleet peer1
  "$HOLD" set dispatch --kind resource --by human --until released "mine"
  sed -i 's/^granted: .*/granted: agent-7/' "$AGENT_HOLD_DIR/dispatch"   # a grant on their hold takes an ask, tested above
  "$HOLD" set runners --by human --until '+1 hour' "an hour"
  run "$HOLD" set fleet --by human --until released "all of it"
  assert_success
  assert_line 'already held: dispatch'
  run grep -E '^(granted|reason):' "$AGENT_HOLD_DIR/dispatch"
  assert_output "$(printf 'granted: agent-7\nreason: mine')"
  run grep -E '^(until|reason):' "$AGENT_HOLD_DIR/runners"
  assert_output 'reason: all of it'
}

@test "release fleet keeps a hold someone else set, and names it" {
  group_fleet peer1
  "$HOLD" set fleet --by human --until released "pause"
  "$HOLD" release promote --by human
  "$HOLD" set promote --by coordinator "a red"
  run "$HOLD" release fleet --by human
  assert_success
  assert_line --partial 'kept: promote, held by coordinator: a red'
  assert_line --regexp '^peer1 +held: promote$'
}

@test "a machine that does not answer or reads behind is named, and the exit is 1" {
  group_fleet peer1 peer2 peer3
  echo peer2 > "$SANDBOX/down"; echo peer3 > "$SANDBOX/late"
  bats_require_minimum_version 1.5.0
  run --separate-stderr "$HOLD" set fleet --by human --until released "pause"
  assert_failure 1
  # The whole report is on stderr, the one stream kblab shows of a failure.
  assert_output ''
  output=$stderr; mapfile -t lines <<<"$stderr"
  assert_line --regexp '^peer1 +held: dispatch promote runners$'
  assert_line --regexp '^peer2 +no answer; it reads the change on its next sync'
  assert_line --regexp '^peer3 +released \(behind; it catches up on its next sync\)$'
  run "$HOLD" check dispatch
  assert_failure 1
}

@test "a roster that names no machine, or an origin that did not read, is a failure and not a confirmed pause" {
  group_fleet
  run "$HOLD" show fleet
  assert_failure 1
  assert_output --partial 'the roster names no other machine'
  group_fleet peer1
  touch "$SANDBOX/offline"
  run "$HOLD" show fleet
  assert_failure 1
  assert_output --partial 'could not read the newest holds first'
  run head -n 1 "$SANDBOX/calls"
  assert_output 'store-sync fresh'
}

@test "set fleet over someone else's hold keeps it under, through a re-set, and release fleet puts it back" {
  group_fleet peer1
  "$HOLD" set promote --by coordinator --scope home-config "a red"
  "$HOLD" set dispatch --kind load --by fleet-pace "hot"
  cp "$AGENT_HOLD_DIR/promote" "$SANDBOX/before"
  run "$HOLD" set fleet --by human --until '+1 hour' "pause"
  assert_success
  assert_line --partial 'covered: promote, held by coordinator: a red'
  assert_line --partial 'covered: dispatch, held by fleet-pace: hot'
  "$HOLD" set fleet --by human --until released "longer"
  run "$HOLD" list
  refute_output --partial 'coordinator'
  run "$HOLD" release fleet --by human
  assert_success
  assert_line --partial 'kept: promote, held by coordinator: a red'
  assert_line --partial 'kept: dispatch, held by fleet-pace: hot'
  assert_line --regexp '^peer1 +held: dispatch promote$'
  run diff "$SANDBOX/before" "$AGENT_HOLD_DIR/promote"
  assert_success
}

@test "a covered hold whose until has passed is not put back" {
  group_fleet peer1
  "$HOLD" set promote --by coordinator --until '+1 hour' --kind resource "a red"
  sed -i 's/^until: .*/until: 2020-01-01T00:00:00+0000/' "$AGENT_HOLD_DIR/promote"
  under="$(base64 < "$AGENT_HOLD_DIR/promote" | tr -d '\n')"
  "$HOLD" set fleet --by human --until released "pause"
  printf 'under: %s\n' "$under" >> "$AGENT_HOLD_DIR/promote"
  run "$HOLD" release fleet --by human
  assert_success
  assert_line 'released: promote'
}

@test "any release of dispatch or runners picks up the answers given while held, and of another resource none" {
  group_fleet
  "$HOLD" set land --by ops "x"; "$HOLD" release land --by ops
  run grep -c ask-resume "$SANDBOX/calls"
  assert_output 0
  "$HOLD" set runners --by ops "x"; "$HOLD" release runners --by ops
  "$HOLD" set dispatch --by ops "x"; "$HOLD" release dispatch --by ops
  run grep -c 'ask-resume --all' "$SANDBOX/calls"
  assert_output 2
}
