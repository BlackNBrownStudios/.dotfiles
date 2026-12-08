# shellcheck shell=bash
# shellcheck disable=SC2034 # the RETAINED* results are read by the chip that sources this
# retained.sh: the newest retained agents/<host>/summary/<kind> document agent-mqtt-publish sends, for the
# chips that lay one out (needs.sh: overview, projects.sh: projects, chain.sh: bar). Sourced. A host that left the fleet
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
  local conf="${AGENT_MQTT_CONF:-${XDG_CONFIG_HOME:-$HOME/.config}/agent-mqtt.env}" msgs age
  RETAINED='' RETAINED_HOST='' RETAINED_AS_OF=0 RETAINED_WHY=''
  # shellcheck disable=SC1090
  [ -r "$conf" ] && . "$conf"
  [ -n "${AGENT_MQTT_HOST:-}" ] || { RETAINED_WHY="no broker: AGENT_MQTT_HOST is unset (~/.config/agent-mqtt.env)"; return 1; }
  msgs="$(timeout $((RETAINED_WAIT_SECS + 3)) mosquitto_sub -h "$AGENT_MQTT_HOST" -p "${AGENT_MQTT_PORT:-1883}" \
    -t "agents/+/summary/$1" --retained-only -W "$RETAINED_WAIT_SECS" \
    -F '{"topic":"%t","doc":%p}' 2>/dev/null)"
  RETAINED="$(jq -Rcn '[inputs | fromjson? | select(type == "object" and (.doc | type) == "object")]
    | map(select(.doc | '"$2"')) | max_by(.doc.as_of // 0) // empty' <<< "$msgs" 2>/dev/null)"
  [ -n "$RETAINED" ] || { RETAINED_WHY="no host sent a $3 on agents/+/summary/$1"; return 1; }
  RETAINED_HOST="$(jq -r '.topic | split("/")[1]' <<< "$RETAINED")"
  RETAINED_AS_OF="$(jq -r '.doc.as_of // 0 | floor' <<< "$RETAINED")"
  age=$(( ${RETAINED_NOW:-$(date +%s)} - RETAINED_AS_OF ))
  ((age <= RETAINED_STALE_SECS)) || { RETAINED_WHY="the newest $3 is $((age / 60))m old (from $RETAINED_HOST)"; return 1; }
}
