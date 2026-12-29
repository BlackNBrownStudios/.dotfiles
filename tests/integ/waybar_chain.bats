#!/usr/bin/env bats
# chain.sh: one stage of the work chain, custom/chain-<state>, laid out from its node of
# `hub bar --json` .chain on the retained agents/<host>/summary/bar (plan jsut-vectorized-crown P3).
# What these pin: each node's text, class and tooltip come from the document and nothing is counted
# here; a count over 999 is shortened; a `N stuck` sub shows as xN; an unread count is a red `-`;
# no document, one older than BAR_STALE_SECS (three missed minute sends), or one with no node for the state reads `<word> ?` in amber;
# a node's summary lines (the Running node's one per machine) sit above its rows; the summary and
# rows are capped to the bar channel's lines with +N more; what hub-core could not read shows in
# amber; the chain chips share one broker read; the modules are gated and registered.
setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/chain.sh"
  W="$REPO_ROOT/.config/waybar"
  export PANGO_PALETTE=/nonexistent AGENT_MQTT_CONF=/nonexistent AGENT_MQTT_HOST=broker.test
  export FX="$BATS_TEST_TMPDIR" CHAIN_NOW=100000 TZ=UTC
  export CHAIN_CACHE="$FX/cache"
  G="#a6e34a" Y="#ffcc2f" R="#ef5734" D="#7f7f7f"
  : > "$FX/msgs"
  factory_with '.states |= map(if .id == "queued" then del(.chip) else .chip = ({inbox: "In", done: "Done"}[.id] // .chip) end)'
  # The broker (tests/helpers/stubs/mosquitto_sub): each line of $FX/msgs is one retained message,
  # `<topic> <payload>`; it logs its arguments to $FX/msgs.args.
  export MQTT_SUB_FIXTURE="$FX/msgs"
}

text() { jq -r .text <<< "$output"; }
class() { jq -r .class <<< "$output"; }
tip() { jq -r .tooltip <<< "$output"; }

# mknode <key> <chip> <count|null> <sub> <tone> <why> <more> [rows...]: one chain node as JSON.
mknode() {
  local k="$1" chip="$2" count="$3" sub="$4" tone="$5" why="$6" more="$7"
  shift 7
  jq -cn --arg k "$k" --arg chip "$chip" --argjson count "$count" --arg sub "$sub" --arg tone "$tone" \
    --arg why "$why" --argjson more "$more" '$ARGS.positional as $rows
    | {key: $k, chip: $chip, label: $k, count: $count, sub: (if $sub == "" then null else $sub end),
       tone: $tone, why: (if $why == "" then null else $why end), rows: $rows, more: $more, to: null}' \
    --args "$@"
}

# send <host> <as_of> <errors-json> <node-json>...: one host's summary/bar with a chain.
send() {
  local host="$1" at="$2" errs="$3"
  shift 3
  printf 'agents/%s/summary/bar %s\n' "$host" "$(jq -cn --argjson at "$at" \
    --argjson errs "$errs" '{as_of: $at, errors: $errs, chain: {nodes: [inputs], stale: false,
      as_of: "06:00", error: null}}' <<< "$(printf '%s\n' "$@")")" >> "$FX/msgs"
}

@test "an ok node is its chip and count in plain text, and the hover its label, count and rows" {
  send main 99940 '[]' "$(mknode done Done '"10"' "" ok "" 0 'ar-1 the chain doc' 'ar-2 <b>tags</b> & more')"
  run "$MODULE" done
  assert_success
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
  assert_equal "$(class)" ok
  run tip
  assert_line --index 0 "<b>Done</b>  10"
  assert_line --index 1 "ar-1 the chain doc"
  assert_line --index 2 "ar-2 &lt;b&gt;tags&lt;/b&gt; &amp; more"
  # A young document needs no as-of line: a stale one never draws rows (the test below).
  refute_output --partial "lease holder"
  grep -q -- "-t agents/+/summary/bar --retained-only" "$FX/msgs.args"
}

@test "a warn count is amber with its why, and a count past 999 is shortened" {
  send main 99940 '[]' "$(mknode inbox In '"1412"' "" warn "the oldest line is 3d old" 0)" \
    "$(mknode done Done '"12345"' "" ok "" 0)"
  run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$D'>In</span> <span color='$Y'>1.4k</span>"
  assert_equal "$(class)" warn
  run tip
  assert_line --index 0 "<b>Inbox</b>  1412"
  assert_line --index 1 "<span color='$Y'>The oldest line is 3d old.</span>"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 12k"
}

@test "a stage held on purpose is blue, not red, and its hover still says why" {
  send main 99940 '[]' "$(mknode done Done '"259"' "" neutral "held by human since Dec 23: paused" 0)"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> <span color='#6cb6ff'>259</span>"
  assert_equal "$(class)" ok
  run tip
  assert_line --index 1 "<span color='#6cb6ff'>Held by human since Dec 23: paused.</span>"
}

@test "a stuck sub-count shows as xN beside the count" {
  send main 99940 '[]' "$(mknode running R '"27"' "2 stuck" warn "2 runs stuck" 0)"
  run "$MODULE" running
  assert_equal "$(text)" "<span color='$D'>R</span> <span color='$Y'>27 x2</span>"
  run tip
  assert_line --index 0 "<b>Running</b>  27, 2 stuck"
}

@test "the Running hover opens with hub-core's Machines lines, one per machine, before the table" {
  local n
  n="$(mknode running R '"20"' "" ok "" 0 'ready to close 2' 'dotfiles a, opus' | jq -c '.summary = [
    "cachyos-x8664-main 19 sessions, 16 free (opus 18, sonnet 1)", "razer-laptop 1 session, 48 free (<x> & y 1)"]
    | .head = ["PROJECT", "TASK"] | .table = [["dotfiles", "a"]] | .table_at = 1')"
  send main 99940 '[]' "$n"
  run "$MODULE" running
  run tip
  assert_line --index 0 "<b>Running</b>  20"
  assert_line --index 1 "cachyos-x8664-main 19 sessions, 16 free (opus 18, sonnet 1)"
  assert_line --index 2 "razer-laptop 1 session, 48 free (&lt;x&gt; &amp; y 1)"
  assert_line --index 3 "ready to close 2"
  assert_line --index 4 "<tt><b>PROJECT   TASK</b>"
  # Negative control: a node with no summary has no machine line and no extra blank.
  send main 99941 '[]' "$(mknode done Done '"10"' "" ok "" 0 'ar-1 the chain doc')"
  rm -f "$CHAIN_CACHE"
  run "$MODULE" done
  run tip
  assert_line --index 1 "ar-1 the chain doc"
  refute_output --partial "sessions"
}

@test "a squeezed hover keeps to the line cap and counts the machine lines it cut in +N more" {
  printf '[channel.bar]\nmax_lines = 8\nmax_line = 60\n' > "$FX/channels.toml"
  export COMMS_CHANNELS="$FX/channels.toml"
  send main 99940 '[]' "$(mknode running R '"9"' "" ok "" 0 r1 r2 r3 | jq -c '.summary = ["m1", "m2", "m3", "m4", "m5"]')"
  run "$MODULE" running
  run tip
  # 8 lines: the head, a blank, 4 machine lines, a blank, +N more (the 3 rows and the 5th machine).
  assert_equal "$(wc -l <<< "$output")" 8
  assert_line --index 4 "m4"
  assert_line --index 5 "+4 more"
  refute_output --partial "m5"
  refute_output --partial "r1"
}

@test "an unread count is a red -, never 0" {
  send main 99940 '["gh pr list: <rate> limited & slow"]' "$(mknode review CI null "" bad "gh could not be read" 0)"
  run "$MODULE" review
  assert_equal "$(text)" "<span color='$D'>CI</span> <span color='$R'>-</span>"
  assert_equal "$(class)" critical
  run tip
  assert_line --index 0 "<b>Review</b>  -"
  assert_output --partial "<span color='$Y'>Not read: gh pr list: &lt;rate&gt; limited &amp; slow</span>"
}

@test "no document, a stale one, or no node for the state reads the chip word and ? in amber" {
  run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$Y'>In ?</span>"
  assert_equal "$(class)" warn
  assert_output --partial "no host sent a summary/bar on agents/+/summary/bar"
  rm -f "$CHAIN_CACHE"
  MQTT_SUB_FIXTURE="$FX/none" MQTT_SUB_RC=1 run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$Y'>In ?</span>"
  assert_output --partial "cannot reach the broker broker.test:1883"
  rm -f "$CHAIN_CACHE"
  send main 99000 '[]' "$(mknode inbox In '"5"' "" ok "" 0)"
  run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$Y'>In ?</span>"
  assert_output --partial "the newest summary/bar is 16m old (from main)"
  run "$MODULE" queued
  assert_equal "$(text)" "<span color='$Y'>queued ?</span>"
}

@test "a document three minutes old still draws its count, one second older reads ?" {
  send main 99820 '[]' "$(mknode done Done '"7"' "" ok "" 0)"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 7"
  rm -f "$CHAIN_CACHE"
  : > "$FX/msgs"
  send main 99819 '[]' "$(mknode done Done '"7"' "" ok "" 0)"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$Y'>Done ?</span>"
  assert_output --partial "summary/bar is 3m old"
}

@test "the newest document wins over a former lease holder's retained copy" {
  send old 99000 '[]' "$(mknode done Done '"1"' "" ok "" 0)"
  send main 99940 '[]' "$(mknode done Done '"10"' "" ok "" 0)"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
}

@test "the rows are capped to the bar channel's lines, the rest counted in +N more" {
  printf '[channel.bar]\nmax_lines = 8\nmax_line = 40\n' > "$FX/channels.toml"
  export COMMS_CHANNELS="$FX/channels.toml"
  send main 99940 '[]' "$(mknode backlog Board '"13"' "" ok "" 5 r1 r2 r3 r4 r5 r6 r7 r8)"
  run "$MODULE" backlog
  run tip
  # 8 lines: the head, a blank, 5 rows, +N more.
  assert_line --index 1 "r1"
  assert_line --index 5 "r5"
  assert_line --index 6 "+8 more"
  refute_output --partial "r6"
}

@test "the chain chips share one broker read while it is young" {
  send main 99940 '[]' "$(mknode inbox In '"5"' "" ok "" 0)" "$(mknode done Done '"10"' "" ok "" 0)"
  run "$MODULE" inbox
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
  run wc -l < "$FX/msgs.args"
  assert_output 1
}

@test "each chain module is gated on signal 10 and registered" {
  for s in inbox queued running done; do
    run sed -n "/\"custom\/chain-$s\": {/,/^    }/p" "$W/config.base"
    assert_output --partial "modules.sh gate custom/chain-$s \$HOME/.config/waybar/chain.sh $s"
    assert_output --partial '"signal": 10,'
    run grep -c "|custom/chain-$s\$" "$W/modules.registry"
    assert_output 1
  done
}

# hub-core's table (chain.rs `head`, `table`, `table_at`): the rows from table_at are drawn as one
# <tt> block of padded columns under a bold head, prose rows around it stay plain. Negative
# control: a node with no table draws its rows as they are.
@test "a node's table is one aligned <tt> block under its head, prose rows outside it" {
  node="$(mknode queued Q '"3"' "" ok "" 0 'lead line' 'high web: a' 'low shop-front: b' | jq -c \
    '.head = ["PRI", "PROJECT", "TASK"] | .table = [["high", "web", "a"], ["low", "shop-front", "b"]] | .table_at = 1')"
  send main 99940 '[]' "$node"
  run "$MODULE" queued
  run tip
  assert_line --index 1 "lead line"
  assert_line --index 2 "<tt><b>PRI   PROJECT     TASK</b>"
  assert_line --index 3 "high  web         a"
  assert_line --index 4 "low   shop-front  b</tt>"
  refute_output --partial "high web: a"
  rm -f "$CHAIN_CACHE"
  : > "$FX/msgs"
  send main 99940 '[]' "$(mknode queued Q '"1"' "" ok "" 0 'high web: a')"
  run "$MODULE" queued
  run tip
  assert_line --index 1 "high web: a"
  refute_output --partial "<tt>"
}
