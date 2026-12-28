#!/usr/bin/env bats
# fleet_switch.sh: the chip that says whether the fleet is on, laid out from `.fleet` of the retained
# agents/<host>/summary/bar. What these pin: ON is green; a deliberate pause is blue and never a level
# colour, with its end time when it has one; a part hold names what is held and what still runs; holds
# hub-core could not read, no document, a stale one or one from an older hub read `?` in amber, never ON.
setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/fleet_switch.sh"
  export AGENT_MQTT_CONF=/nonexistent AGENT_MQTT_HOST=broker.test
  export FX="$BATS_TEST_TMPDIR" CHAIN_NOW=100000 TZ=UTC
  export CHAIN_CACHE="$FX/cache" MQTT_SUB_FIXTURE="$FX/msgs"
  ON=$'\uf011' HELD=$'\uf04c' # the power and pause icons, as escapes so no editor can strip them
  G="#a6e34a" Y="#ffcc2f" B="#6cb6ff"
  : > "$FX/msgs"
}

text() { jq -r .text <<< "$output"; }
class() { jq -r .class <<< "$output"; }
tip() { jq -r .tooltip <<< "$output"; }
# send <as_of> <fleet-json>: the lease holder's summary/bar.
send() { printf 'agents/main/summary/bar {"as_of":%s,"errors":[],"fleet":%s}\n' "$1" "$2" > "$FX/msgs"; }
# held <resource> <until|null>: one hold, set at 03:00 by the human.
held() { printf '{"resource":"%s","by":"human","since":10800,"until":%s,"why":"checking <all> of it"}' "$1" "$2"; }

@test "nothing held reads ON in green" {
  send 99990 '{"state":"on","held":[],"runs":["dispatch","runners","promote","land"],"until":null,"error":null}'
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "<span color='$G'>$ON ON</span>"
  assert_equal "$(class)" ok
}

@test "the fleet's own hold leaves it ON and is named, never Nothing is held" {
  send 99990 "{\"state\":\"on\",\"held\":[],\"paced\":[$(held land null)],\"runs\":[\"dispatch\"],\"until\":null,\"error\":null}"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$G'>$ON ON</span>"
  run tip
  refute_output --partial "Nothing is held"
  assert_line "The fleet holds back by itself:"
  assert_line --partial "<b>land</b> held by human"
  assert_line "Still on: dispatch"
}

@test "a pause until released is a blue PAUSED, and the hover says who, since when and why" {
  send 99990 "{\"state\":\"paused\",\"held\":[$(held dispatch null),$(held runners null)],\"runs\":[\"land\"],\"until\":null,\"error\":null}"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$B'>$HELD PAUSED</span>"
  assert_equal "$(class)" held
  run tip
  assert_line --index 0 "<b>Fleet</b>  paused on purpose, until released"
  assert_line --partial "<b>dispatch</b> held by human since Thu 01 Jan 03:00, until released: checking &lt;all&gt; of it"
  assert_line "Still on: land"
}

@test "a pause that ends by itself says when" {
  # 111600 is 07:00 on the day CHAIN_NOW is in, so the clock needs no date.
  send 99990 "{\"state\":\"paused\",\"held\":[$(held dispatch 111600),$(held runners 111600)],\"runs\":[],\"until\":111600,\"error\":null}"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$B'>$HELD PAUSED until 07:00</span>"
  run tip
  assert_line --partial "ends 07:00"
  refute_output --partial "Still on"
}

@test "a part hold reads PARTLY and names what is held and what still runs" {
  send 99990 "{\"state\":\"partly\",\"held\":[$(held promote null)],\"runs\":[\"dispatch\",\"runners\",\"land\"],\"until\":null,\"error\":null}"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$B'>$HELD PARTLY</span>"
  run tip
  assert_line --partial "<b>promote</b> held by human"
  assert_line "Still on: dispatch, runners, land"
}

@test "unread holds, no document, a stale one and an older hub's all read ? in amber, never ON" {
  unknown() {
    rm -f "$CHAIN_CACHE"
    run "$MODULE"
    assert_success
    assert_equal "$(text)" "<span color='$Y'>$ON ?</span>"
    assert_equal "$(class)" warn
    assert_equal "$(tip | grep -c "$1")" 1
  }
  unknown "no host sent"
  send 99990 '{"state":"unknown","held":[],"runs":[],"until":null,"error":"holds: denied"}'
  unknown "holds: denied"
  send 99990 null
  unknown "older hub"
  # 180 seconds old still counts; one second more is a stopped publisher.
  send 99819 '{"state":"on","held":[],"runs":[],"until":null,"error":null}'
  unknown "old (from main)"
}
