# shellcheck shell=bash
# shellcheck disable=SC2034 # the RETAINED* results are read by the chip that sources this
# retained.sh: the newest retained agents/<host>/summary/<kind> document agent-mqtt-publish sends, for the
# chips that lay one out (projects.sh: projects and overview, chain.sh, fleet_switch.sh and health.sh: bar). Sourced. A host that left the fleet
# lease keeps its last retained copy, so the newest `as_of` wins; each line is parsed alone, so one host's
# broken payload hides no other's document. The broker is the one the publisher sends to, from its env file.

# How long mosquitto_sub reads after connecting. The retained messages arrive on connect (about
# 1s over the LAN); 2 leaves a slow tick a margin before it reads as "?".
RETAINED_WAIT_SECS=2
# The publisher's full run is every 5 minutes, and a reader it cuts off repeats its last send for 15
# (EXPIRE_AFTER), so a document older than this is a stopped publisher or a source that keeps failing.
# A caller whose document comes more often sets its own bound after sourcing (chain.sh).
RETAINED_STALE_SECS=900

# retained_newest <kind> <jq test of .doc> <what> -> rc 0 with RETAINED (the {"topic","doc"} line),
# RETAINED_HOST and RETAINED_AS_OF set from the newest document the test keeps; rc 1 with RETAINED_WHY when
# no broker is set, no host sent one, or the newest is older than RETAINED_STALE_SECS (against
# RETAINED_NOW, else now). <what> names the document in RETAINED_WHY.
retained_newest() {
  local conf="${AGENT_MQTT_CONF:-${XDG_CONFIG_HOME:-$HOME/.config}/agent-mqtt.env}" msgs age rc
  local host="${AGENT_MQTT_HOST:-}" port="${AGENT_MQTT_PORT:-}"
  RETAINED='' RETAINED_HOST='' RETAINED_AS_OF=0 RETAINED_WHY=''
  # The env file fills what the environment leaves unset; an exported broker wins, on a chip's second read
  # too: the file sets these locals, never the caller's own.
  local AGENT_MQTT_HOST='' AGENT_MQTT_PORT=''
  # shellcheck disable=SC1090
  [ -r "$conf" ] && . "$conf"
  host="${host:-${AGENT_MQTT_HOST:-}}" port="${port:-${AGENT_MQTT_PORT:-1883}}"
  [ -n "$host" ] || { RETAINED_WHY="no broker: AGENT_MQTT_HOST is unset (~/.config/agent-mqtt.env)"; return 1; }
  command -v mosquitto_sub >/dev/null 2>&1 || { RETAINED_WHY="mosquitto_sub is not installed"; return 1; }
  # mosquitto_sub exits 27 when -W ends and 1 when it cannot connect.
  msgs="$(timeout $((RETAINED_WAIT_SECS + 3)) mosquitto_sub -h "$host" -p "$port" \
    -t "agents/+/summary/$1" --retained-only -W "$RETAINED_WAIT_SECS" \
    -F '{"topic":"%t","doc":%p}' 2>/dev/null)" && rc=0 || rc=$?
  [ -n "$msgs" ] || ((rc == 0 || rc == 27)) || { RETAINED_WHY="cannot reach the broker $host:$port"; return 1; }
  RETAINED="$(jq -Rcn '[inputs | fromjson? | select(type == "object" and (.doc | type) == "object")]
    | map(select(.doc | '"$2"')) | max_by(.doc.as_of // 0) // empty' <<< "$msgs" 2>/dev/null)"
  [ -n "$RETAINED" ] || { RETAINED_WHY="no host sent a $3 on agents/+/summary/$1"; return 1; }
  RETAINED_HOST="$(jq -r '.topic | split("/")[1]' <<< "$RETAINED")"
  RETAINED_AS_OF="$(jq -r '.doc.as_of // 0 | floor' <<< "$RETAINED")"
  age=$(( ${RETAINED_NOW:-$(date +%s)} - RETAINED_AS_OF ))
  ((age <= RETAINED_STALE_SECS)) || { RETAINED_WHY="the newest $3 is $((age / 60))m old (from $RETAINED_HOST)"; return 1; }
}

# The lease holder sends summary/bar every minute (agent-mqtt-bar.timer, `agent-mqtt-publish --bar`), so
# three missed sends is a stopped publisher, not a slow one.
BAR_STALE_SECS=180
# The chips that read summary/bar tick together: the first takes the broker read under the lock and the
# rest take its copy while it is this young, so a tick is one read, not one per chip.
BAR_SHARE_SECS=10
# A chip waits this long for another chip's read before it reads on its own.
BAR_LOCK_SECS=5

# retained_bar -> rc 0 with BAR_DOC (the newest summary/bar document) and BAR_AS_OF; rc 1 with
# RETAINED_WHY. The shared copy is "ok <as_of>" then the document, or "no <why>"; a young one is read as
# it is (mv replaces it whole), an old one is re-read under the lock.
# Env: CHAIN_CACHE (the copy), CHAIN_NOW (the clock).
retained_bar() {
  local cache="${CHAIN_CACHE:-${XDG_RUNTIME_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}}/waybar-chain.$UID}" status='' at='' lock
  BAR_DOC='' BAR_AS_OF=0
  if ! _bar_fresh "$cache"; then
    exec {lock}>"$cache.lock"
    flock -w "$BAR_LOCK_SECS" "$lock" || true
    _bar_fresh "$cache" || { _bar_read > "$cache.tmp.$$"; mv -f "$cache.tmp.$$" "$cache"; }
    exec {lock}>&-
  fi
  { read -r status at; IFS= read -rd '' BAR_DOC; } < "$cache"
  RETAINED_WHY="${at:-cannot read the shared copy $cache}"
  [ "$status" = ok ] || return 1
  BAR_AS_OF="$at"
}
_bar_fresh() { ((EPOCHSECONDS - $(stat -c %Y "$1" 2>/dev/null || echo 0) <= BAR_SHARE_SECS)); }
_bar_read() {
  local RETAINED_STALE_SECS=$BAR_STALE_SECS RETAINED_NOW="${CHAIN_NOW:-$EPOCHSECONDS}"
  if retained_newest bar '.as_of | type == "number"' summary/bar; then
    printf 'ok %s\n%s\n' "$RETAINED_AS_OF" "$(jq -c .doc <<< "$RETAINED")"
  else
    printf 'no %s\n' "$RETAINED_WHY"
  fi
}
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
