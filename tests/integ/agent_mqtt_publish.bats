#!/usr/bin/env bats
# agent-mqtt-publish: the agent fleet mirrored into Home Assistant over MQTT discovery.
#
# The broker is a stub that appends `topic<TAB>payload` per call, so these pin what HA
# would receive. Three properties carry the file:
#   DIFF     a repeat run with nothing changed sends nothing; a change sends only that topic.
#   DELETE   a runner whose conf goes away gets an empty retained discovery message,
#            or HA keeps a ghost sensor forever.
#   INERT    with no broker configured it is a silent no-op, because agentctl calls it
#            from every status write on every machine.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  PUB="$REPO_ROOT/.local/bin/agent-mqtt-publish"
  PUBLOG="$NOTES_FIXTURE/mqtt.log"
  : > "$PUBLOG"
  cat > "$SANDBOX/bin/mosquitto_pub" <<'EOF'
#!/usr/bin/env bash
t="" m=""
while [ $# -gt 0 ]; do
  case "$1" in -h) printf '%s\n' "$2" >> "$NOTES_FIXTURE/mqtt.hosts"; shift 2 ;; -t) t="$2"; shift 2 ;; -m) m="$2"; shift 2 ;; *) shift ;; esac
done
[ -n "${MQTT_STUB_FAIL:-}" ] && exit 1
# MQTT_STUB_MISSES=N: the first N calls fail, then the broker answers.
if [ -n "${MQTT_STUB_MISSES:-}" ]; then
  n=$(cat "$NOTES_FIXTURE/mqtt.calls" 2>/dev/null || echo 0); echo $((n + 1)) > "$NOTES_FIXTURE/mqtt.calls"
  [ "$n" -lt "$MQTT_STUB_MISSES" ] && exit 1
fi
printf '%s\t%s\n' "$t" "$m" >> "$NOTES_FIXTURE/mqtt.log"
EOF
  chmod +x "$SANDBOX/bin/mosquitto_pub"
  # The resolver: `getent ahosts <name>` answers 192.0.2.7 and counts each lookup in getent.calls;
  # GETENT_STUB_MISSES=N fails the first N.
  cat > "$SANDBOX/bin/getent" <<'EOF'
#!/usr/bin/env bash
[ "$1" = ahosts ] || exit 2
n=$(cat "$NOTES_FIXTURE/getent.calls" 2>/dev/null || echo 0); echo $((n + 1)) > "$NOTES_FIXTURE/getent.calls"
[ "$n" -lt "${GETENT_STUB_MISSES:-0}" ] && exit 2
printf '192.0.2.7       STREAM %s\n192.0.2.7       DGRAM  \n' "$2"
[ -n "${GETENT_STUB_SECOND:-}" ] && printf '%s STREAM\n' "$GETENT_STUB_SECOND"
exit 0
EOF
  chmod +x "$SANDBOX/bin/getent"

  # This host holds the fleet lease unless a test says otherwise (FLEET_LEASE_RC), and Sentinel's
  # (FLEET_LEASE_SENTINEL_RC).
  printf '#!/usr/bin/env bash\n[ "$1 $2 $3" = "held --lane sentinel" ] && exit "${FLEET_LEASE_SENTINEL_RC:-0}"\n[ "$1" = held ] && exit "${FLEET_LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"
  chmod +x "$SANDBOX/bin/fleet-lease"

  # Stubbed so the host's own hub never reads the host's Prometheus into a test.
  overview_stub 'exit 1'

  export AGENT_MQTT_BACKOFF=0
  export AGENT_MQTT_HOST=stub AGENT_MQTT_HOST_ID=testhost TZ=UTC

  seed_runner alpha
  seed_status alpha working bnb-platform 'sprint resume' 1789700000
  printf 'WORKED' > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  seed_watch skill-drift TRIP
  printf '1789000000' > "$WATCH_STATE_DIR/skill-drift.since"
}

# The hub stub answers `hub bar --json` and `hub projects --json` from $NOTES_FIXTURE/<verb>.json (none: it
# fails), logging each run to <verb>.runs; every other call, `hub phone --json` here, runs the body a test gives.
overview_stub() {
  printf '#!/usr/bin/env bash\ncase "$1" in bar|projects) echo x >> "$NOTES_FIXTURE/$1.runs"; cat "$NOTES_FIXTURE/$1.json" 2>/dev/null; exit ;; esac\n%s\n' "$1" > "$SANDBOX/bin/hub"
  chmod +x "$SANDBOX/bin/hub"
}

# cards_stub <doc> [<body>]: agent-web's /widget.json?figures=true answers <doc> through a curl stub
# that logs its argv to curl.args, a line each, and fails a request with no key header; <body>, when
# given, runs instead of the answer (a hang). Any other URL (the push poke) exits 0.
cards_stub() {
  local body
  # shellcheck disable=SC2016 # the stub expands it
  body=${2:-'cat "$NOTES_FIXTURE/cards.out" 2>/dev/null || exit 22'}
  printf '%s' "$1" > "$NOTES_FIXTURE/cards.out"
  mkdir -p "$XDG_CONFIG_HOME/agent-web"
  printf 'k3y\n' > "$XDG_CONFIG_HOME/agent-web/widget.token"
  cat > "$SANDBOX/bin/curl" <<STUB
#!/usr/bin/env bash
printf '%s\\n' "\$@" >> "\$NOTES_FIXTURE/curl.args"
case "\${!#}" in */widget.json?figures=true) ;; *) exit 0 ;; esac
printf '%s\\n' "\$@" | grep -qx 'Authorization: Bearer {{key:trim}}' || exit 22
$body
STUB
  chmod +x "$SANDBOX/bin/curl"
  # The cards are read on the lease host only, as summary/dispatch is: fleet-dispatch here, lease held.
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fleet-dispatch"; chmod +x "$SANDBOX/bin/fleet-dispatch"
}

payload() { awk -F'\t' -v t="$1" '$1 == t { sub(/^[^\t]*\t/, ""); print }' "${2:-$PUBLOG}" | tail -1; }

# age_reads <id> <when>: summary/<id>'s last read, its reader's last start and its last send, each dated <when>.
age_reads() {
  local f
  for f in "read/agents%testhost%summary%$1" "read/agents%testhost%summary%$1.lock" "sent/agents%testhost%summary%$1"; do
    if [ -e "$HOME/.local/state/agent-mqtt/$f" ]; then touch -d "$2" "$HOME/.local/state/agent-mqtt/$f"; fi
  done
}

@test "unconfigured: no broker host means no output and no broker call" {
  unset AGENT_MQTT_HOST
  run "$PUB"
  assert_success
  assert_output ''
  [ ! -s "$PUBLOG" ]
}

@test "runner state and attributes land on its state topic" {
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/runner/alpha)"
  assert_equal "$(jq -r .state <<< "$p")" working
  assert_equal "$(jq -r .project <<< "$p")" bnb-platform
  assert_equal "$(jq -r .item <<< "$p")" 'sprint resume'
  assert_equal "$(jq -r .last_outcome <<< "$p")" WORKED
  assert_equal "$(jq -r .updated <<< "$p")" '2026-09-18T02:53:20+00:00'
}

@test "runner numbers ride beside the text, since mqtt2prom drops text" {
  printf '1000000' > "$NOTES_FIXTURE/systemctl.show.agentctl@alpha.service.ExecMainStartTimestampMonotonic"
  printf '4500000' > "$NOTES_FIXTURE/systemctl.show.agentctl@alpha.service.ExecMainExitTimestampMonotonic"
  run "$PUB" --dry-run
  assert_success
  p="$(payload agents/testhost/runner/alpha <(printf '%s\n' "$output"))"
  assert_equal "$(jq -c '[.updated_epoch, .duration_s, .outcome_code]' <<< "$p")" '[1789700000,3,0]'
}

@test "outcome_code: 0 ok, 1 warn, 2 fail, null when no outcome is recorded" {
  local w c
  for w in WORKED:0 NOOP:0 BLOCKED:1 PENDING:1 FAILED:2 STALLED:2; do
    printf '%s' "${w%:*}" > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
    c="$(jq -r .outcome_code <<< "$(payload agents/testhost/runner/alpha <("$PUB" --dry-run))")"
    assert_equal "${w%:*} $c" "${w%:*} ${w#*:}"
  done
  rm "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  assert_equal "$(jq -r .outcome_code <<< "$(payload agents/testhost/runner/alpha <("$PUB" --dry-run))")" null
}

@test "duration_s is null while a run is in flight or when the unit never ran" {
  run "$PUB" --dry-run
  assert_equal "$(jq -r .duration_s <<< "$(payload agents/testhost/runner/alpha <(printf '%s\n' "$output"))")" null
  # exit stamp from the previous run, start stamp from the one running now
  printf '9000000' > "$NOTES_FIXTURE/systemctl.show.agentctl@alpha.service.ExecMainStartTimestampMonotonic"
  printf '4500000' > "$NOTES_FIXTURE/systemctl.show.agentctl@alpha.service.ExecMainExitTimestampMonotonic"
  run "$PUB" --dry-run
  assert_equal "$(jq -r .duration_s <<< "$(payload agents/testhost/runner/alpha <(printf '%s\n' "$output"))")" null
}

@test "discovery config names a stable entity and points at the state topic" {
  run "$PUB" --quiet
  c="$(payload homeassistant/sensor/agent_testhost_runner_alpha/config)"
  assert_equal "$(jq -r .default_entity_id <<< "$c")" sensor.agent_alpha
  assert_equal "$(jq -r .unique_id <<< "$c")" agent_testhost_runner_alpha
  assert_equal "$(jq -r .state_topic <<< "$c")" agents/testhost/runner/alpha
  assert_equal "$(jq -r .expire_after <<< "$c")" 900
}

@test "a tripped watch is published with its since timestamp" {
  run "$PUB" --quiet
  p="$(payload agents/testhost/watch/skill_drift)"
  assert_equal "$(jq -r .state <<< "$p")" TRIP
  assert_equal "$(jq -r .since <<< "$p")" '2026-09-10T00:26:40+00:00'
  assert_equal "$(jq -r .since_epoch <<< "$p")" 1789000000
  c="$(payload homeassistant/sensor/agent_testhost_watch_skill_drift/config)"
  assert_equal "$(jq -r .default_entity_id <<< "$c")" sensor.agent_watch_skill_drift
}

@test "the dispatch queue is fleet-dispatch's own stats, published as they come" {
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && echo %s\n' "'{\"state\":3,\"runnable\":3,\"runnable_urgent\":1,\"flapping_items\":0,\"flapping\":[]}'" > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  run "$PUB" --quiet
  p="$(payload agents/testhost/summary/dispatch)"
  assert_equal "$(jq -c '[.state, .runnable_urgent]' <<< "$p")" '[3,1]'
  c="$(payload homeassistant/sensor/agent_testhost_summary_dispatch/config)"
  assert_equal "$(jq -r .name <<< "$c")" 'Dispatch queue'
}

# A machine Sentinel left keeps the watch states it last wrote; republished, they read as live reds
# (razer-laptop, 2026-12-02). Off Sentinel's lease none are sent, and the ones sent before are retracted.
@test "a machine that does not hold Sentinel's lease sends no watches and retracts the ones it sent" {
  "$PUB" --quiet
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/watch/skill_drift)")" TRIP
  : > "$PUBLOG"
  FLEET_LEASE_SENTINEL_RC=1 run "$PUB" --quiet
  assert_success
  grep -qxF "agents/testhost/watch/skill_drift"$'\t' "$PUBLOG"
  grep -qxF "homeassistant/sensor/agent_testhost_watch_skill_drift/config"$'\t' "$PUBLOG"
  # The runners still go out: only the watch states follow Sentinel.
  : > "$PUBLOG"
  FLEET_LEASE_SENTINEL_RC=1 run "$PUB" --full --quiet
  run grep -q "/watch/" "$PUBLOG"
  assert_failure
  grep -q "^agents/testhost/runner/alpha"$'\t' "$PUBLOG"
}

# A machine with no lease record yet (rc 2), or whose fleet-lease is missing or broken (127), cannot
# tell whether it runs Sentinel, so it keeps the watch states it sent instead of clearing every watch
# entity until its next renew.
@test "a machine that knows no holder of Sentinel's lease keeps the watches it sent" {
  "$PUB" --quiet
  for rc in 2 127; do
    : > "$PUBLOG"
    FLEET_LEASE_SENTINEL_RC=$rc run "$PUB" --quiet
    assert_success
    run grep -q "watch" "$PUBLOG"
    assert_failure
    [ -f "$HOME/.local/state/agent-mqtt/sent/agents%testhost%watch%skill_drift" ]
  done
}

# ar-4306: a peer that does not hold the lease (its store clone may be days stale) sends no
# summary/dispatch, so the chip's max over hosts reads only the holder's queue.
@test "a machine that does not hold the fleet lease sends no dispatch summary" {
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && echo %s\n' "'{\"state\":3,\"runnable\":328}'" > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_equal "$(payload agents/testhost/summary/dispatch)" ''
}

@test "a machine that loses the fleet lease retracts the dispatch summary it sent" {
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && echo %s\n' "'{\"state\":3,\"runnable\":4}'" > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  "$PUB" --quiet
  assert_equal "$(jq -r .runnable <<< "$(payload agents/testhost/summary/dispatch)")" 4
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  grep -qxF "homeassistant/sensor/agent_testhost_summary_dispatch/config"$'\t' "$PUBLOG"
  grep -qxF "agents/testhost/summary/dispatch"$'\t' "$PUBLOG"
}

# ar-1753: run one after the other, these two readers took a --full run past its unit's 60s at
# load 63. fleet-dispatch here blocks until hub phone has started, so a serial run gets neither.
@test "fleet-dispatch stats and hub phone run side by side, not one after the other" {
  mkfifo "$NOTES_FIXTURE/meet"
  printf '#!/usr/bin/env bash\ntimeout 20 bash -c %s _ "$NOTES_FIXTURE/meet" || exit 1\necho %s\n' \
    "'read -r _ < \"\$1\"'" "'{\"state\":1,\"runnable\":1}'" > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  overview_stub 'timeout 20 bash -c '"'"'echo go > "$1"'"'"' _ "$NOTES_FIXTURE/meet" || exit 1; echo "{\"state\": \"ok\", \"rows\": []}"'
  run "$PUB" --full --quiet
  assert_success
  assert_equal "$(jq -r .runnable <<< "$(payload agents/testhost/summary/dispatch)")" 1
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/summary/overview)")" ok
}

@test "an unreadable dispatch queue publishes no dispatch sensor, rather than a zero" {
  printf '#!/usr/bin/env bash\necho "{\\"error\\":\\"agent-queue unreadable\\"}"; exit 1\n' > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  run "$PUB" --quiet
  assert_equal "$(payload agents/testhost/summary/dispatch)" ''
}

@test "the shepherd numbers are fleet-shepherd's own stats, its state the open due lines; output with no count publishes nothing" {
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && echo %s\n' "'{\"state\":6,\"due\":6,\"unhandled\":1,\"nudges_24h\":40}'" > "$SANDBOX/bin/fleet-shepherd"
  chmod +x "$SANDBOX/bin/fleet-shepherd"
  run "$PUB" --quiet
  p="$(payload agents/testhost/summary/shepherd)"
  assert_equal "$(jq -c '[.state, .unhandled, .nudges_24h]' <<< "$p")" '[6,1,40]'
  c="$(payload homeassistant/sensor/agent_testhost_summary_shepherd/config)"
  assert_equal "$(jq -r .name <<< "$c")" 'Shepherd due lines'
  printf '#!/usr/bin/env bash\necho "{}"\n' > "$SANDBOX/bin/fleet-shepherd"
  : > "$PUBLOG"
  run "$PUB" --quiet
  assert_equal "$(payload agents/testhost/summary/shepherd)" ''
}

@test "the pager is agent-notify's own stats, its state the pages that reached nobody" {
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && echo %s\n' "'{\"raised_24h\":9,\"ntfy_24h\":7,\"none_24h\":2,\"undelivered_1h\":1,\"undelivered_24h\":2}'" > "$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/agent-notify"
  run "$PUB" --quiet
  p="$(payload agents/testhost/summary/pager)"
  assert_equal "$(jq -c '[.state, .raised_24h, .undelivered_1h]' <<< "$p")" '[2,9,1]'
  c="$(payload homeassistant/sensor/agent_testhost_summary_pager/config)"
  assert_equal "$(jq -r .name <<< "$c")" 'Pages undelivered (24h)'
}

@test "agent-notify with no stats publishes no pager sensor, rather than a zero" {
  printf '#!/usr/bin/env bash\necho "usage: agent-notify"; exit 2\n' > "$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/agent-notify"
  run "$PUB" --quiet
  assert_equal "$(payload agents/testhost/summary/pager)" ''
}

# sessions_figures <headline> <working> <need you>: the lease host's cards document, with the Sessions figures.
sessions_figures() {
  overview_stub 'exit 1'
  cards_stub "{\"state\":\"ok\",\"figures\":{\"sessions_headline\":$1,\"sessions_working\":$2,\"sessions_need_you\":$3},\"sections\":[]}"
}

@test "the sessions figures are hub-core's, every host, not a count of this host's panes" {
  # Three panes here, but the Sessions card counts 9 over every host: the sensor says 9.
  printf 'a:1\t~\tp1\tt1\nb:1\t!\tp2\tt2\nc:1\t\xe2\x9c\x93\tp3\tt3\n' > "$NOTES_FIXTURE/agent-panel.list"
  sessions_figures 9 4 2
  run "$PUB" --quiet
  p="$(payload agents/testhost/summary/sessions)"
  assert_equal "$(jq -r .state <<< "$p")" 9
  assert_equal "$(jq -r .working <<< "$p")" 4
  assert_equal "$(jq -r .attention <<< "$p")" 2
  assert_equal "$(jq -r '.sessions | length' <<< "$p")" 3
}

@test "a host that reads no cards publishes no session figure, never a pane count" {
  printf 'a:1\t~\tp1\tt1\nb:1\t!\tp2\tt2\n' > "$NOTES_FIXTURE/agent-panel.list"
  run "$PUB" --quiet
  p="$(payload agents/testhost/summary/sessions)"
  assert_equal "$(jq -c '[.state, .working, .attention]' <<< "$p")" '[null,null,null]'
  assert_equal "$(jq -r '.sessions | length' <<< "$p")" 2
}

@test "sessions are grouped per project like the waybar module, most urgent status wins" {
  printf 'a:1\t~\tplatform\tt1\na:2\t!\tplatform\tt2\nb:1\t\xe2\x9c\x93\tdotfiles\tt3\n' > "$NOTES_FIXTURE/agent-panel.list"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/sessions/platform)"
  assert_equal "$(jq -r .state <<< "$p")" attention
  assert_equal "$(jq -r .glyphs <<< "$p")" '~!'
  assert_equal "$(jq -r .count <<< "$p")" 2
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/sessions/dotfiles)")" idle
  c="$(payload homeassistant/sensor/agent_testhost_sessions_platform/config)"
  assert_equal "$(jq -r .default_entity_id <<< "$c")" sensor.agent_sessions_platform
}

@test "each session carries its bucket from the fleet state document, joined by target" {
  printf 'a:1\t\xe2\x9c\x93\tplatform\tt1\na:2\t~\tplatform\tt2\n' > "$NOTES_FIXTURE/agent-panel.list"
  mkdir -p "$XDG_STATE_HOME/fleet"
  echo '{"schema":1,"generated_at":"2026-10-28T20:00:00Z","sessions":[{"target":"a:1","bucket":"NEEDS"}],"main":[{"repo":"unity-core-playground","reason":"red"}],"counts":{"NEEDS":1,"STALLED":0}}' \
    > "$XDG_STATE_HOME/fleet/state.json"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/sessions)"
  assert_equal "$(jq -c .main_red <<< "$p")" '["unity-core-playground"]'
  assert_equal "$(jq -r '.sessions[0].bucket' <<< "$p")" NEEDS
  # a session the document has not seen yet has no bucket; it is never guessed
  assert_equal "$(jq -r '.sessions[1].bucket' <<< "$p")" null
  # every bucket the document counts is named, an empty one as 0, so a reader keyed on the
  # bucket never keeps an emptied bucket's last count; the counts are the document's own
  assert_equal "$(jq -c -S .buckets <<< "$p")" '{"NEEDS":1,"STALLED":0,"unknown":0}'
  assert_equal "$(jq -r .fleet_state_at <<< "$p")" 2026-10-28T20:00:00Z
  assert_equal "$(jq -r .needs <<< "$(payload agents/testhost/sessions/platform)")" 1
}

@test "the shepherd pass's pane (label shepherd in the document) is not a session" {
  printf 'a:1\t~\tplatform\tt1\nhub/dotfiles:9\t~\tdotfiles\tpass\n' > "$NOTES_FIXTURE/agent-panel.list"
  mkdir -p "$XDG_STATE_HOME/fleet"
  echo '{"schema":1,"sessions":[{"target":"hub/dotfiles:9","bucket":"WORKING","labels":["manual","shepherd"]}],"counts":{"WORKING":0}}' \
    > "$XDG_STATE_HOME/fleet/state.json"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/sessions)"
  assert_equal "$(jq -r '.sessions | length' <<< "$p")" 1
  assert_equal "$(jq -r '.sessions[0].target' <<< "$p")" a:1
  assert_equal "$(payload agents/testhost/sessions/dotfiles)" ''
  # negative control: manual alone is still a session
  jq '.sessions[0].labels = ["manual"]' "$XDG_STATE_HOME/fleet/state.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$XDG_STATE_HOME/fleet/state.json"
  run "$PUB" --quiet
  assert_equal "$(jq -r '.sessions | length' <<< "$(payload agents/testhost/summary/sessions)")" 2
}

@test "no fleet state document: sessions still publish, with no bucket" {
  printf 'a:1\t~\tplatform\tt1\n' > "$NOTES_FIXTURE/agent-panel.list"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/sessions)"
  assert_equal "$(jq -r '.sessions | length' <<< "$p")" 1
  assert_equal "$(jq -r '.sessions[0].bucket' <<< "$p")" null
  assert_equal "$(jq -c .main_red <<< "$p")" '[]'
}

@test "a project whose last session closed is deleted from HA" {
  printf 'a:1\t~\tplatform\tt1\nb:1\t~\tdotfiles\tt3\n' > "$NOTES_FIXTURE/agent-panel.list"
  "$PUB" --quiet
  : > "$PUBLOG"
  printf 'b:1\t~\tdotfiles\tt3\n' > "$NOTES_FIXTURE/agent-panel.list"
  run "$PUB" --quiet
  assert_success
  grep -qxF "homeassistant/sensor/agent_testhost_sessions_platform/config"$'\t' "$PUBLOG"
  run grep -qxF "homeassistant/sensor/agent_testhost_sessions_dotfiles/config"$'\t' "$PUBLOG"
  assert_failure
}

@test "diff: a second run with nothing changed sends nothing" {
  "$PUB" --quiet
  [ -s "$PUBLOG" ]
  : > "$PUBLOG"
  run "$PUB" --quiet
  assert_success
  [ ! -s "$PUBLOG" ]
}

@test "diff: a status change sends exactly that runner's state topic" {
  "$PUB" --quiet
  : > "$PUBLOG"
  seed_status alpha error bnb-platform 'boom' 1789700100
  run "$PUB" --quiet
  assert_success
  assert_equal "$(wc -l < "$PUBLOG")" 1
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/runner/alpha)")" error
}

@test "diff: a changed discovery config also resends that entity's state" {
  "$PUB" --quiet
  : > "$PUBLOG"
  # Simulate a config change by corrupting the cached copy of alpha's discovery payload.
  printf 'stale' > "$HOME/.local/state/agent-mqtt/sent/homeassistant%sensor%agent_testhost_runner_alpha%config"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(wc -l < "$PUBLOG")" 2
  [ -n "$(payload agents/testhost/runner/alpha)" ]
}

@test "full: republishes everything even when unchanged (feeds expire_after)" {
  "$PUB" --quiet
  n="$(wc -l < "$PUBLOG")"
  : > "$PUBLOG"
  run "$PUB" --full --quiet
  assert_success
  assert_equal "$(wc -l < "$PUBLOG")" "$n"
}

@test "delete: a runner whose conf is removed gets empty retained config and state" {
  "$PUB" --quiet
  : > "$PUBLOG"
  rm "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$PUB" --quiet
  assert_success
  grep -qxF "homeassistant/sensor/agent_testhost_runner_alpha/config"$'\t' "$PUBLOG"
  grep -qxF "agents/testhost/runner/alpha"$'\t' "$PUBLOG"
}

@test "negative control: a runner that still exists is NOT deleted" {
  "$PUB" --quiet
  : > "$PUBLOG"
  seed_runner beta
  run "$PUB" --quiet
  assert_success
  run grep -qxF "homeassistant/sensor/agent_testhost_runner_alpha/config"$'\t' "$PUBLOG"
  assert_failure
}

@test "broker down: fails fast, and the next run retries what was not sent" {
  MQTT_STUB_FAIL=1 run "$PUB" --quiet
  assert_failure
  [ ! -s "$PUBLOG" ]
  run "$PUB" --quiet
  assert_success
  [ -n "$(payload agents/testhost/runner/alpha)" ]
}

@test "broker miss: a message is retried and the run still succeeds, so one miss loses nothing" {
  MQTT_STUB_MISSES=2 run "$PUB" --quiet
  assert_success
  [ -n "$(payload agents/testhost/runner/alpha)" ]
}

@test "broker miss: retries are bounded, so a broker that stays down still fails the run" {
  MQTT_STUB_MISSES=99 AGENT_MQTT_RETRIES=2 run "$PUB" --quiet
  assert_failure
  [ ! -s "$PUBLOG" ]
  [ "$(cat "$NOTES_FIXTURE/mqtt.calls")" = 3 ]
}

@test "broker miss: a non-integer backoff or retry count falls back to the default, not a crash" {
  MQTT_STUB_MISSES=1 AGENT_MQTT_BACKOFF=0.5 AGENT_MQTT_RETRIES=x run "$PUB" --quiet
  assert_success
  [ -n "$(payload agents/testhost/runner/alpha)" ]
}

@test "broker lookup: one per run, and every call goes to that address, not the name (ar-2310)" {
  run "$PUB" --full --quiet
  assert_success
  [ "$(cat "$NOTES_FIXTURE/getent.calls")" = 1 ]
  [ "$(sort -u "$NOTES_FIXTURE/mqtt.hosts")" = 192.0.2.7 ]
  [ "$(wc -l < "$NOTES_FIXTURE/mqtt.hosts")" -gt 1 ]
}

@test "broker lookup: a name with two addresses stays the name, so libmosquitto tries each" {
  GETENT_STUB_SECOND=2001:db8::7 run "$PUB" --quiet
  assert_success
  [ "$(sort -u "$NOTES_FIXTURE/mqtt.hosts")" = stub ]
}

@test "broker lookup: a missed lookup is retried and the run still succeeds" {
  GETENT_STUB_MISSES=1 run "$PUB" --quiet
  assert_success
  [ -n "$(payload agents/testhost/runner/alpha)" ]
  [ "$(cat "$NOTES_FIXTURE/getent.calls")" = 2 ]
}

@test "broker lookup: a name that never resolves fails the run with nothing sent" {
  GETENT_STUB_MISSES=99 AGENT_MQTT_RETRIES=2 run "$PUB"
  assert_failure
  assert_output --partial "cannot resolve broker stub"
  [ ! -s "$PUBLOG" ]
  [ "$(cat "$NOTES_FIXTURE/getent.calls")" = 3 ]
}

# --runner is agentctl's report after a skipped start: the whole snapshot cost about 9s of CPU on every
# lease-skipped tick of every singleton (ar-7541), and a skip changes one runner's status.
@test "--runner sends that runner's entity alone: no summary reader runs and nothing is deleted (ar-7541)" {
  "$PUB" --quiet
  : > "$PUBLOG"
  seed_runner beta
  seed_status beta idle '' '' 1789700200
  rm "$AGENTCTL_CONF_DIR/alpha.conf"
  overview_stub 'echo x >> "$NOTES_FIXTURE/phone.runs"; exit 1'
  run "$PUB" --quiet --runner beta
  assert_success
  assert_equal "$(wc -l < "$PUBLOG")" 2
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/runner/beta)")" idle
  run grep -c '^agents/testhost/runner/alpha'$'\t' "$PUBLOG"
  assert_output 0
  [ ! -e "$NOTES_FIXTURE/phone.runs" ]
  # Negative control: the whole run does read the summaries and delete the runner whose conf went. The first
  # run's failed hub phone counts as a read inside READER_TTL (ar-7869), so it is dated past that.
  age_reads overview "2 minutes ago"
  run "$PUB" --quiet
  assert_success
  [ -e "$NOTES_FIXTURE/phone.runs" ]
  grep -qxF "agents/testhost/runner/alpha"$'\t' "$PUBLOG"
}

# A --runner run is agentctl's hook inside a runner unit: behind a whole snapshot's lock (30-60s on
# --full) it gives up within 2s rather than spend the hook's 5s budget, and leaves its runner in
# pending/ for the next run that holds the lock (ar-8477).
@test "--runner behind a held lock gives up within 2s; the next locked run sends that runner" {
  "$PUB" --quiet
  : > "$PUBLOG"
  seed_status alpha error '' '' 1789700300
  exec {held}>"$HOME/.local/state/agent-mqtt/lock"
  flock "$held"
  local t0=$SECONDS
  run "$PUB" --runner alpha
  exec {held}>&-
  assert_success
  assert_output --partial "lock busy"
  [ $((SECONDS - t0)) -lt 5 ] # under agentctl's 5s publish budget
  [ ! -s "$PUBLOG" ]
  [ -e "$HOME/.local/state/agent-mqtt/pending/alpha" ]
  # A --bar run reads no runner of its own, so alpha goes out only through pending/.
  run "$PUB" --quiet --bar
  assert_success
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/runner/alpha)")" error
  [ ! -e "$HOME/.local/state/agent-mqtt/pending/alpha" ]
}

@test "--runner: a runner with no conf sends nothing; a name that is not one is refused" {
  "$PUB" --quiet
  : > "$PUBLOG"
  run "$PUB" --quiet --runner ghost
  assert_success
  [ ! -s "$PUBLOG" ]
  run "$PUB" --quiet --runner '../alpha'
  assert_failure 2
  run "$PUB" --quiet --runner
  assert_failure 2
  run "$PUB" --quiet --full --runner alpha
  assert_failure 2
}

@test "--runner still sends the feed line, so a lease skip on a former holder turns its lease_holder false" {
  "$PUB" --quiet
  assert_equal "$(payload agents/testhost/summary/feed)" '{"lease_holder":true}'
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet --runner alpha
  assert_success
  assert_equal "$(wc -l < "$PUBLOG")" 1
  assert_equal "$(payload agents/testhost/summary/feed)" '{"lease_holder":false}'
}

@test "dry-run prints the snapshot and never calls the broker" {
  run "$PUB" --dry-run
  assert_success
  assert_output --partial $'agents/testhost/runner/alpha\t'
  [ ! -s "$PUBLOG" ]
}

# ── numeric fields for Prometheus ─────────────────────────────────────────────
# mqtt2prom (kpetremann/mqtt-exporter) keeps only numeric/boolean JSON fields, so the
# text `state` never reaches Prometheus. These booleans are what the Command Center
# dashboard counts; without them "watches tripped" and "runners failed" cannot be drawn.

@test "a watch carries tripped and stale booleans" {
  local now; now="$(date +%s)"
  seed_watch fresh-ok OK '' "$(( now - 60 ))"
  seed_watch dead-ok  OK '' "$(( now - 3600 ))"
  printf '%s' "$(( now - 60 ))" > "$WATCH_STATE_DIR/skill-drift.lastrun"
  run "$PUB" --quiet
  assert_success
  local t f d
  t="$(payload agents/testhost/watch/skill_drift)"
  f="$(payload agents/testhost/watch/fresh_ok)"
  d="$(payload agents/testhost/watch/dead_ok)"
  assert_equal "$(jq -c '[.tripped, .stale]' <<< "$t")" '[true,false]'
  assert_equal "$(jq -c '[.tripped, .stale]' <<< "$f")" '[false,false]'
  assert_equal "$(jq -c '[.tripped, .stale]' <<< "$d")" '[false,true]'
}

@test "a watch whose lib calls fail publishes stale, quarantined and severity as null, never false (ar-8863)" {
  local now lib; now="$(date +%s)"
  lib="$SANDBOX/badlib.sh"   # the real lib with its fleet-bench store call failing (status 3, so the reader sees 2)
  printf '. %q\n_WATCH_BIN=store_fails\nstore_fails() { return 3; }\n' "$REPO_ROOT/.local/lib/sentinel-watch.sh" > "$lib"
  printf '%s' "$now" > "$WATCH_STATE_DIR/skill-drift.lastrun"
  SENTINEL_WATCH_LIB="$lib" run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[.state, .stale, .quarantined, .severity, .severity_rank]' <<< "$(payload agents/testhost/watch/skill_drift)")" '["TRIP",null,null,null,null]'
}

@test "a paused watch with a leftover TRIP state publishes quarantined false even when lib calls fail (ar-8863)" {
  local lib="$SANDBOX/badlib.sh"   # the real lib with its fleet-bench store call failing (status 3, so the reader sees 2)
  printf '. %q\n_WATCH_BIN=store_fails\nstore_fails() { return 3; }\n' "$REPO_ROOT/.local/lib/sentinel-watch.sh" > "$lib"
  mv "$WATCH_DIR/skill-drift.yaml" "$WATCH_DIR/skill-drift.yaml.paused"
  SENTINEL_WATCH_LIB="$lib" run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[.state, .paused, .stale, .quarantined]' <<< "$(payload agents/testhost/watch/skill_drift)")" '["PAUSED",true,false,false]'
}

# The command-center catch-all weights a tripped watch by this rank: a low watch warns,
# any other goes red (ar-2795: a low fyi watch held cc:overall_status red for months).
@test "a watch carries its manifest severity and a numeric rank; missing or unknown is normal" {
  seed_watch low-one TRIP
  printf 'severity: low  # fyi\n' >> "$WATCH_DIR/low-one.yaml"
  seed_watch urgent-one TRIP
  printf 'severity: "urgent"\n' >> "$WATCH_DIR/urgent-one.yaml"
  seed_watch odd-one TRIP
  printf 'severity: medium\n' >> "$WATCH_DIR/odd-one.yaml"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/low_one)")" '["low",1]'
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/urgent_one)")" '["urgent",4]'
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/odd_one)")" '["normal",2]'
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/skill_drift)")" '["normal",2]'
}


# mqtt2prom drops text, so the Command Center cannot read `system` as a label: each id also rides
# as a system_<id> boolean, and Prometheus takes the system from that key's name (ar-6154).
@test "a watch carries its manifest's system ids and bookkeeping flag; a manifest with neither carries none" {
  seed_watch both TRIP
  printf 'system: [tests, ci-runners]\nbookkeeping: true\n' >> "$WATCH_DIR/both.yaml"
  seed_watch one OK
  printf 'system: deploy\n' >> "$WATCH_DIR/one.yaml"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[.system, .bookkeeping]' <<< "$(payload agents/testhost/watch/both)")" '["ci-runners,tests",true]'
  assert_equal "$(jq -c '[.system_tests, .system_ci_runners, .system_deploy]' <<< "$(payload agents/testhost/watch/both)")" '[true,true,null]'
  assert_equal "$(jq -c '[.system, .bookkeeping, .system_deploy]' <<< "$(payload agents/testhost/watch/one)")" '["deploy",false,true]'
  # skill-drift (seeded in setup) names no system and no bookkeeping
  assert_equal "$(jq -c '[.system, .bookkeeping, ([keys[] | select(startswith("system_"))] | length)]' <<< "$(payload agents/testhost/watch/skill_drift)")" '["",false,0]'
}

@test "when the manifest reader fails, watches publish no labels rather than empty ones" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/sm-broken"; chmod +x "$SANDBOX/bin/sm-broken"
  SENTINEL_MANIFEST="$SANDBOX/bin/sm-broken" run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[has("system"), has("bookkeeping"), .tripped]' <<< "$(payload agents/testhost/watch/skill_drift)")" '[false,false,true]'
}

# A probe's `page:` level (alertmanager-fleet: warning-only alerts page normal) is the trip's level,
# so the rollup reads it, not the manifest's fixed fallback, while the watch is TRIP.
@test "a tripped watch carries its trip's level over the manifest severity; a stale level file is ignored" {
  seed_watch paged-one TRIP
  printf 'severity: high\n' >> "$WATCH_DIR/paged-one.yaml"
  printf 'normal' > "$WATCH_STATE_DIR/paged-one.level"
  seed_watch ok-one OK
  printf 'severity: high\n' >> "$WATCH_DIR/ok-one.yaml"
  printf 'low' > "$WATCH_STATE_DIR/ok-one.level"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/paged_one)")" '["normal",2]'
  assert_equal "$(jq -c '[.severity, .severity_rank]' <<< "$(payload agents/testhost/watch/ok_one)")" '["high",3]'
}

# A quarantine (watch-companion-loop quarantine) demotes a red to a warning in the rollup:
# true only while UNTIL is ahead and the watch is still red, so a lapsed or OK one never hides.
@test "a watch is quarantined only while its quarantine is in force and it is still red" {
  now=$(date +%s)
  # the store's quarantine dir, the one record every lease holder reads (ar-7628)
  export SENTINEL_QUARANTINE="$SANDBOX/quarantine"; mkdir -p "$SENTINEL_QUARANTINE"
  printf '%s ar-1 %s waits on the provider\n' $(( now + 3600 )) "$now" > "$SENTINEL_QUARANTINE/skill-drift.quarantine"
  seed_watch lapsed TRIP
  printf '%s ar-1 %s gone\n' $(( now - 60 )) "$now" > "$SENTINEL_QUARANTINE/lapsed.quarantine"
  seed_watch green OK
  printf '%s ar-1 %s fine\n' $(( now + 3600 )) "$now" > "$SENTINEL_QUARANTINE/green.quarantine"
  # a copy left in this machine's watch state is not the record
  seed_watch local-only TRIP
  printf '%s ar-1 %s stale\n' $(( now + 3600 )) "$now" > "$WATCH_STATE_DIR/local-only.quarantine"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -c .quarantined <<< "$(payload agents/testhost/watch/skill_drift)")" true
  assert_equal "$(jq -c .quarantined <<< "$(payload agents/testhost/watch/lapsed)")" false
  assert_equal "$(jq -c .quarantined <<< "$(payload agents/testhost/watch/green)")" false
  assert_equal "$(jq -c .quarantined <<< "$(payload agents/testhost/watch/local_only)")" false
}
@test "a scheduled runner whose last run STALLED, or any runner whose state is error, is failed" {
  seed_runner beta
  seed_status beta error dotfiles 'x' 1789700000
  seed_runner gamma
  printf "SCHEDULE='*:7/30'\n" >> "$AGENTCTL_CONF_DIR/gamma.conf"
  seed_status gamma idle dotfiles 'x' 1789700000
  printf 'STALLED' > "$AGENTCTL_STATE_DIR/gamma/last-outcome"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -r .failed <<< "$(payload agents/testhost/runner/alpha)")" false
  assert_equal "$(jq -r .failed <<< "$(payload agents/testhost/runner/beta)")" true
  assert_equal "$(jq -r .failed <<< "$(payload agents/testhost/runner/gamma)")" true
  assert_equal "$(jq -r '.running | type' <<< "$(payload agents/testhost/runner/alpha)")" boolean
}

# fleet-liveness's roster: a conf with no SCHEDULE and no AUTOSTART=yes is fired by hand, and its
# one old STALLED run held the Overview agents/runners row yellow for months (ar-328).
@test "a hand-fired runner's old STALLED or FAILED run is not failed; AUTOSTART=yes counts as fired" {
  seed_runner hand
  seed_status hand idle dotfiles 'x' 1789700000
  printf 'STALLED' > "$AGENTCTL_STATE_DIR/hand/last-outcome"
  seed_runner boot
  printf 'AUTOSTART=yes\n' >> "$AGENTCTL_CONF_DIR/boot.conf"
  seed_status boot idle dotfiles 'x' 1789700000
  printf 'FAILED' > "$AGENTCTL_STATE_DIR/boot/last-outcome"
  run "$PUB" --quiet
  assert_success
  assert_equal "$(jq -r .failed <<< "$(payload agents/testhost/runner/hand)")" false
  assert_equal "$(jq -r .outcome_code <<< "$(payload agents/testhost/runner/hand)")" 2
  assert_equal "$(jq -r .failed <<< "$(payload agents/testhost/runner/boot)")" true
}

@test "overview: the widget's rows ride as an attribute, past HA's 255-char state limit" {
  overview_stub "jq -cn --arg h \"\$(printf 'x%.0s' {1..600})\" '{state: \"warn\", rows: [{level: \"ok\", head: \"needs\", text: \$h}]}'"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/overview)"
  assert_equal "$(jq -r .state <<< "$p")" warn
  assert_equal "$(jq -r '.rows[0].text | length' <<< "$p")" 600
  c="$(payload homeassistant/sensor/agent_testhost_summary_overview/config)"
  assert_equal "$(jq -r .name <<< "$c")" "Fleet overview"
  assert_equal "$(jq -r .json_attributes_topic <<< "$c")" agents/testhost/summary/overview
}

@test "cards: agent-web's widget document rides as an attribute and its state is the worst card's level" {
  doc='{"version":0,"title":"Fleet","updated_at":"2026-11-21T20:00:00Z","state":"bad","figures":{"queue_on_deck":13,"done_headline":12},"sections":[{"id":"queue","items":[{"kind":"metric","value":"13","unit":"on deck, 1..."},{"kind":"pill","label":"Held","value":"4"}]}]}'
  cards_stub "$doc"
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/cards)"
  # The publisher half of the card parity (hub-core phone::tests::every_card_figure_reads_the_same_on_every_surface):
  # it adds, drops and recounts nothing, so HA and the waybar chips read hub's figures as hub wrote them.
  assert_equal "$(jq -cS . <<< "$p")" "$(jq -cS . <<< "$doc")"
  assert_equal "$(jq -r .state <<< "$p")" bad
  assert_equal "$(jq -r .updated_at <<< "$p")" 2026-11-21T20:00:00Z
  assert_equal "$(jq -r '.sections[0].items[1].label' <<< "$p")" Held
  assert_equal "$(jq -r .figures.queue_on_deck <<< "$p")" 13
  c="$(payload homeassistant/sensor/agent_testhost_summary_cards/config)"
  assert_equal "$(jq -r .name <<< "$c")" "Fleet cards"
  assert_equal "$(jq -r .json_attributes_topic <<< "$c")" agents/testhost/summary/cards
  # The key reaches curl from its file (--variable), never in argv.
  grep -qx "key@$XDG_CONFIG_HOME/agent-web/widget.token" "$NOTES_FIXTURE/curl.args"
  run ! grep -q k3y "$NOTES_FIXTURE/curl.args"
}

# Negative control: with no widget key there is nothing to open agent-web with, so the cards are not
# asked for and no topic goes out (ar-6913).
@test "cards: no widget key, no cards read and no topic" {
  cards_stub '{"version":0,"state":"ok","figures":{"queue_on_deck":13},"sections":[{"id":"queue"}]}'
  rm "$XDG_CONFIG_HOME/agent-web/widget.token"
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/cards)" ]
  run ! grep -q 'widget.json' "$NOTES_FIXTURE/curl.args" 2>/dev/null
}

# Negative control: a host that does not hold the dispatch lease never reads the cards, so a peer's
# stale clone cannot publish a second set of figures.
@test "cards: a host without the lease publishes no cards topic" {
  cards_stub '{"version":0,"state":"ok","figures":{"queue_on_deck":13},"sections":[]}'
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/cards)" ]
}

# Negative control: a failed agent-web read, or output that is not a document, publishes no cards topic;
# the phone overview's rows are not a document either.
@test "cards: a failed run or output with no sections publishes no topic" {
  cards_stub x; rm "$NOTES_FIXTURE/cards.out"   # lease host, agent-web fails
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/cards)" ]
  cards_stub '{"state": "ok", "rows": []}'
  age_reads cards "2 minutes ago"   # past READER_TTL, so this run reads the new document
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/cards)" ]
}

# Negative control: a failed or hollow overview publishes nothing rather than a blank widget.
@test "overview: a failed run or one with no rows publishes no topic" {
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/overview)" ]
  overview_stub 'echo "{\"state\": \"ok\"}"'
  age_reads overview "2 minutes ago"   # past READER_TTL, so this run reads the new document
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/overview)" ]
}

@test "overview: a run inside the TTL repeats the sent payload, an older one renders again" {
  overview_stub 'echo x >> "$NOTES_FIXTURE/renders"; echo "{\"state\": \"ok\", \"rows\": [\"h$(wc -l < "$NOTES_FIXTURE/renders")\"]}"'
  "$PUB" --quiet
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 1
  assert_equal "$(jq -r .rows[0] <<< "$(payload agents/testhost/summary/overview)")" h1
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 1
  assert_equal "$(grep -c '^agents/testhost/summary/overview' "$PUBLOG")" 2
  age_reads overview "2 minutes ago"
  "$PUB" --quiet
  assert_equal "$(jq -r .rows[0] <<< "$(payload agents/testhost/summary/overview)")" h2
}

# ar-7869: the TTL rode the sent file, which a diff run rewrites only on a change, so an unchanged
# document was read again by every hook once its first send aged past READER_TTL.
@test "a reader whose document did not change is not read again inside the TTL (ar-7869)" {
  overview_stub 'echo x >> "$NOTES_FIXTURE/renders"; echo "{\"state\": \"ok\", \"rows\": [1]}"'
  "$PUB" --quiet
  age_reads overview "2 minutes ago"
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 2
  # The second read sent nothing (same payload), so the sent file is still two minutes old.
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 2
}

# ar-7869: agentctl cuts its publish at 5s with timeout, which kills the process group; a reader
# killed mid-read was started again by the next hook. The reader now runs in its own session.
@test "a publish cut off mid-read leaves its reader to land; the next run starts none and takes that read (ar-7869)" {
  mkfifo "$NOTES_FIXTURE/gate"
  overview_stub 'echo x >> "$NOTES_FIXTURE/renders"; timeout 20 bash -c '"'"'read -r _ < "$1"'"'"' _ "$NOTES_FIXTURE/gate" || exit 1; echo "{\"state\": \"ok\", \"rows\": [\"late\"]}"'
  run timeout 3 "$PUB" --quiet
  assert_failure 124
  # In flight: a diff run starts no second reader and publishes the rest now.
  run timeout 10 "$PUB" --quiet
  assert_success
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 1
  [ -n "$(payload agents/testhost/runner/alpha)" ]
  [ -z "$(payload agents/testhost/summary/overview)" ]
  timeout 10 bash -c 'echo go > "$1"' _ "$NOTES_FIXTURE/gate"
  # A --full run awaits the reader in flight (or finds its read landed) and sends that read.
  run timeout 15 "$PUB" --full --quiet
  assert_success
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 1
  assert_equal "$(jq -r .rows[0] <<< "$(payload agents/testhost/summary/overview)")" late
}

# A diff try that died with its unit's cgroup holds later diff runs off for READER_TTL, never the --full
# run: a held-off --full kept the projects chip on one document for 30m (2026-12-06).
@test "a start that landed nothing holds diff runs off inside the TTL, not the --full run (ar-7869)" {
  overview_stub 'echo x >> "$NOTES_FIXTURE/renders"; echo "{\"state\": \"ok\", \"rows\": [1]}"'
  mkdir -p "$HOME/.local/state/agent-mqtt/read"
  touch "$HOME/.local/state/agent-mqtt/read/agents%testhost%summary%overview.lock"
  "$PUB" --quiet
  [ ! -e "$NOTES_FIXTURE/renders" ]
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 1
  # NEGATIVE CONTROL: a start older than the TTL holds nothing off.
  age_reads overview "2 minutes ago"
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/renders")" 2
}

# ar-2310: every hook re-ran fleet-dispatch stats (21s at load 6) under the lock, so the --full
# timer run waited out its 20s lock budget and then crossed TimeoutStartSec=60.
@test "dispatch: a run inside the TTL repeats the sent stats, an older one reads them again" {
  printf '#!/usr/bin/env bash\necho x >> "$NOTES_FIXTURE/stats"\necho "{\\"state\\":1,\\"runnable\\":$(wc -l < "$NOTES_FIXTURE/stats")}"\n' > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  "$PUB" --quiet
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/stats")" 1
  assert_equal "$(grep -c '^agents/testhost/summary/dispatch' "$PUBLOG")" 2
  assert_equal "$(jq -r .runnable <<< "$(payload agents/testhost/summary/dispatch)")" 1
  age_reads dispatch "2 minutes ago"
  "$PUB" --quiet
  assert_equal "$(jq -r .runnable <<< "$(payload agents/testhost/summary/dispatch)")" 2
}

# ar-4362: `hub bar --json` rides retained on summary/bar, from the lease holder only, as the
# chip hovers' one text source.
seed_bar() {
  printf '%s\n' '{"as_of":1794000000,"sessions":[{"bucket":"NEEDS","task":"t","reason":"1 pending ask(s)"}],"ready":{"total":0,"urgent":0,"high":0,"items":[]},"candidates":[],"drain":null,"errors":[]}' > "$NOTES_FIXTURE/bar.json"
}

@test "bar: the lease holder sends hub bar's document retained on summary/bar, with no HA entity" {
  seed_bar
  run "$PUB" --quiet
  assert_success
  p="$(payload agents/testhost/summary/bar)"
  assert_equal "$(jq -r '.sessions[0].reason' <<< "$p")" '1 pending ask(s)'
  assert_equal "$(jq -r .as_of <<< "$p")" 1794000000
  [ -z "$(payload homeassistant/sensor/agent_testhost_summary_bar/config)" ]
}

# Negative control: a peer's state files may be days old, so only the holder sends.
@test "bar: a machine that does not hold the fleet lease sends no summary/bar" {
  seed_bar
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/bar)" ]
  [ ! -e "$NOTES_FIXTURE/bar.runs" ]
}

@test "bar: a machine that loses the fleet lease retracts the summary/bar it sent" {
  seed_bar
  "$PUB" --quiet
  assert_equal "$(jq -r .as_of <<< "$(payload agents/testhost/summary/bar)")" 1794000000
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  grep -qxF "agents/testhost/summary/bar"$'\t' "$PUBLOG"
}

@test "bar: a failed hub or a document with no sessions list publishes no topic" {
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/bar)" ]
  echo '{"as_of":1}' > "$NOTES_FIXTURE/bar.json"
  age_reads bar "2 minutes ago"   # past READER_TTL, so this run reads the new document
  run "$PUB" --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/bar)" ]
}

# A locked agent-queue store must not hold the publish lock or the --full run past the unit's 60s: every
# slow reader is bounded by READER_TIMEOUT (ar-1486). The outer timeout is under the 30s hang, so a reader
# left unbounded fails the test rather than passing late.
@test "a slow reader that hangs is cut off at its timeout and the run still publishes the rest (ar-1486)" {
  # A child holds the pipe, as hub's agent-queue call would, so the bound must reach past the direct child.
  cards_stub x 'sleep 30 & wait'
  printf '#!/usr/bin/env bash\nsleep 30 & wait\n' > "$SANDBOX/bin/hub"
  printf '#!/usr/bin/env bash\n[ "$1" = stats ] && { sleep 30 & wait; }\nexit 0\n' > "$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/hub" "$SANDBOX/bin/fleet-dispatch"
  AGENT_MQTT_READER_TIMEOUT=1 run timeout 15 "$PUB" --full --quiet
  assert_success
  for t in dispatch overview bar projects cards; do
    assert_equal "$(payload "agents/testhost/summary/$t")" ''
  done
  [ -n "$(payload agents/testhost/runner/alpha)" ]
  [ -n "$(payload agents/testhost/summary/feed)" ]
}

@test "a reader cut off keeps its last send while younger than expire_after, and drops it once older (ar-1486)" {
  overview_stub 'echo "{\"state\": \"ok\", \"rows\": [1]}"'
  "$PUB" --full --quiet
  sent="$HOME/.local/state/agent-mqtt/sent/agents%testhost%summary%overview"
  [ -f "$sent" ]
  overview_stub 'sleep 30 & wait'
  age_reads overview "2 minutes ago"
  : > "$PUBLOG"
  AGENT_MQTT_READER_TIMEOUT=1 run timeout 15 "$PUB" --full --quiet
  assert_success
  assert_equal "$(jq -r .state <<< "$(payload agents/testhost/summary/overview)")" ok
  age_reads overview "20 minutes ago"
  : > "$PUBLOG"
  AGENT_MQTT_READER_TIMEOUT=1 run timeout 15 "$PUB" --full --quiet
  assert_success
  # Dropped: the deletion sends an empty retained payload and forgets the cache file.
  grep -q $'^agents/testhost/summary/overview\t$' "$PUBLOG"
  [ ! -f "$sent" ]
}

@test "bar: a run inside the TTL repeats the sent document, an older one reads hub again" {
  seed_bar
  "$PUB" --quiet
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/bar.runs")" 1
  assert_equal "$(grep -c '^agents/testhost/summary/bar' "$PUBLOG")" 2
  age_reads bar "2 minutes ago"
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/bar.runs")" 2
}

# agent-mqtt-bar.timer runs --bar every minute, so the chain chips can call a document past three
# missed minutes stale: it reads hub bar even inside READER_TTL, sends that one topic, and deletes nothing.
@test "--bar sends a fresh summary/bar alone and deletes nothing; a peer sends nothing" {
  seed_bar
  "$PUB" --quiet
  : > "$PUBLOG"
  rm "$AGENTCTL_CONF_DIR/alpha.conf"
  run "$PUB" --quiet --bar
  assert_success
  assert_equal "$(cut -f1 "$PUBLOG")" agents/testhost/summary/bar
  assert_equal "$(wc -l < "$NOTES_FIXTURE/bar.runs")" 2
  # NEGATIVE CONTROL: off the lease it reads no hub and sends nothing, not even a retraction.
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet --bar
  assert_success
  [ ! -s "$PUBLOG" ]
  assert_equal "$(wc -l < "$NOTES_FIXTURE/bar.runs")" 2
  run "$PUB" --runner alpha --bar
  assert_failure 2
}

# ar-7707: `hub projects --json` rides retained on summary/projects, from the lease holder only, read by
# its --full run alone; each waybar host ran it every minute before.
seed_projects() {
  printf '%s\n' '{"cards":[{"name":"web"}],"board_open":12,"errors":[]}' > "$NOTES_FIXTURE/projects.json"
}

@test "projects: the lease holder sends hub projects' document stamped with as_of on summary/projects, with no HA entity; a peer sends none" {
  seed_projects
  run "$PUB" --full --quiet
  assert_success
  p="$(payload agents/testhost/summary/projects)"
  assert_equal "$(jq -r '.cards[0].name, .board_open' <<< "$p" | paste -sd' ')" 'web 12'
  now="$(date +%s)"
  (( $(jq -r .as_of <<< "$p") >= now - 60 && $(jq -r .as_of <<< "$p") <= now ))
  [ -z "$(payload homeassistant/sensor/agent_testhost_summary_projects/config)" ]
  # NEGATIVE CONTROL: a machine off the lease reads no hub and retracts what it sent.
  rm -f "$NOTES_FIXTURE/projects.runs"
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --full --quiet
  assert_success
  [ ! -e "$NOTES_FIXTURE/projects.runs" ]
  grep -qxF "agents/testhost/summary/projects"$'\t' "$PUBLOG"
}

@test "projects: a failed hub or a document with no cards publishes no topic" {
  run "$PUB" --full --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/projects)" ]
  echo '{"board_open":1}' > "$NOTES_FIXTURE/projects.json"
  run "$PUB" --full --quiet
  assert_success
  [ -z "$(payload agents/testhost/summary/projects)" ]
}

@test "projects: a diff run never reads hub and repeats the last send with its as_of; each --full run reads hub" {
  seed_projects
  "$PUB" --full --quiet
  sent="$HOME/.local/state/agent-mqtt/sent/agents%testhost%summary%projects"
  as_of="$(jq -r .as_of "$sent")"
  touch -d "5 minutes ago" "$sent"
  : > "$PUBLOG"
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/projects.runs")" 1
  [ -z "$(grep "^agents/testhost/summary/projects"$'\t' "$PUBLOG")" ]
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/projects.runs")" 2
  # Every --full run reads hub, even one right after the last; a diff run between them does not hold it off
  # (2026-12-06: diff runs cut at agentctl's 5s budget stamped a try that held every --full run off hub for 30m).
  "$PUB" --quiet
  "$PUB" --full --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/projects.runs")" 3
  [ "$(jq -r .as_of <<< "$(payload agents/testhost/summary/projects)")" -ge "$as_of" ]
}

@test "projects: a diff run retracts a sent document older than EXPIRE_AFTER instead of reading hub" {
  seed_projects
  "$PUB" --full --quiet
  touch -d "20 minutes ago" "$HOME/.local/state/agent-mqtt/sent/agents%testhost%summary%projects"
  : > "$PUBLOG"
  "$PUB" --quiet
  assert_equal "$(wc -l < "$NOTES_FIXTURE/projects.runs")" 1
  grep -qxF "agents/testhost/summary/projects"$'\t' "$PUBLOG"
  # NEGATIVE CONTROL: the next --full run reads hub and sends the document again.
  "$PUB" --full --quiet
  assert_equal "$(jq -r '.cards[0].name' <<< "$(payload agents/testhost/summary/projects)")" web
}

# ar-3920: summary/feed says whether this host holds the fleet lease, so home-config's AgentFeedFrozen
# can count only the holder's feed (mqtt_lease_holder) and a no-lease peer cannot hide a dead holder.
@test "feed: the lease holder marks its feed lease_holder true, retained with no HA entity" {
  run "$PUB" --quiet
  assert_success
  assert_equal "$(payload agents/testhost/summary/feed)" '{"lease_holder":true}'
  [ -z "$(payload homeassistant/sensor/agent_testhost_summary_feed/config)" ]
}

# Negative control: a peer still sends its feed, marked false, so its event publishes are not the holder's.
@test "feed: a machine that does not hold the fleet lease marks its feed lease_holder false" {
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  assert_equal "$(payload agents/testhost/summary/feed)" '{"lease_holder":false}'
  FLEET_LEASE_RC=2 run "$PUB" --dry-run
  assert_success
  assert_line --partial $'agents/testhost/summary/feed\t{"lease_holder":false}'
}

# An exporter keeps a gauge whose topic stops, so losing the lease overwrites the retained true, never retracts it.
@test "feed: a machine that loses the fleet lease overwrites its true with false, never empties it, and a repeat run sends nothing" {
  "$PUB" --quiet
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  assert_equal "$(payload agents/testhost/summary/feed)" '{"lease_holder":false}'
  # The feed topic is never emptied: the false is the one message on it.
  assert_equal "$(grep -c '^agents/testhost/summary/feed'$'\t' "$PUBLOG")" 1
  : > "$PUBLOG"
  FLEET_LEASE_RC=1 run "$PUB" --quiet
  assert_success
  [ ! -s "$PUBLOG" ]
}

# Tilecast push: each run pokes agent-web, broker or not, with the widget key read by curl from its
# file. The stub signals a FIFO when it has run, since the poke is in the background.
@test "push: a run pokes agent-web's push-send with the widget key, even with no broker" {
  unset AGENT_MQTT_HOST
  mkdir -p "$XDG_CONFIG_HOME/agent-web"
  printf 'k3y\n' > "$XDG_CONFIG_HOME/agent-web/widget.token"
  mkfifo "$NOTES_FIXTURE/curl.done"
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$@" > "$NOTES_FIXTURE/curl.args"
echo ran > "$NOTES_FIXTURE/curl.done"
STUB
  chmod +x "$SANDBOX/bin/curl"
  export AGENT_WEB_URL=http://127.0.0.1:1
  run "$PUB" --quiet
  assert_success
  run timeout 10 cat "$NOTES_FIXTURE/curl.done"
  assert_output ran
  grep -qx 'http://127.0.0.1:1/widget/push-send' "$NOTES_FIXTURE/curl.args"
  grep -qx "key@$XDG_CONFIG_HOME/agent-web/widget.token" "$NOTES_FIXTURE/curl.args"
  grep -qx 'Authorization: Bearer {{key:trim}}' "$NOTES_FIXTURE/curl.args"
  # Negative control: the key is never in argv.
  run ! grep -q k3y "$NOTES_FIXTURE/curl.args"
}
