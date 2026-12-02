#!/usr/bin/env bats
# chain.sh: one stage of the work chain, custom/chain-<state>, laid out from its node of
# `hub bar --json` .chain on the retained agents/<host>/summary/bar (plan jsut-vectorized-crown P3).
# What these pin: each node's text, class and tooltip come from the document and nothing is counted
# here; a count over 999 is shortened; a `N stuck` sub shows as xN; an unread count is a red `-`;
# no document, one older than LATE_SECS, or one with no node for the state reads `<word> ?` in amber;
# the rows are capped to the bar channel's lines with +N more; what hub-core could not read shows in
# amber; the six chips share one broker read; the modules are gated and registered.
setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/chain.sh"
  W="$REPO_ROOT/.config/waybar"
  export PANGO_PALETTE=/nonexistent AGENT_MQTT_CONF=/nonexistent AGENT_MQTT_HOST=broker.test
  export FX="$BATS_TEST_TMPDIR" CHAIN_NOW=100000 TZ=UTC
  export CHAIN_CACHE="$FX/cache" AGENT_FLOW_FILE="$FX/flow.json"
  G="#a6e34a" Y="#ffcc2f" R="#ef5734" D="#7f7f7f"
  : > "$FX/msgs"
  echo '{"states":[{"id":"inbox","chip":"In"},{"id":"done","chip":"Done"}]}' > "$FX/flow.json"
  # The broker: each line of $FX/msgs is one retained message, `<topic> <payload>` as -v prints it.
  cat > "$SANDBOX/bin/mosquitto_sub" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FX/sub.args"
cat "$FX/msgs"
exit 27
STUB
  chmod +x "$SANDBOX/bin/mosquitto_sub"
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

# send <host> <as_of> <stale> <errors-json> <node-json>...: one host's summary/bar with a chain.
send() {
  local host="$1" at="$2" stale="$3" errs="$4"
  shift 4
  printf 'agents/%s/summary/bar %s\n' "$host" "$(jq -cn --argjson at "$at" --argjson stale "$stale" \
    --argjson errs "$errs" '{as_of: $at, errors: $errs, chain: {nodes: [inputs], stale: $stale,
      as_of: "06:00", error: null}}' <<< "$(printf '%s\n' "$@")")" >> "$FX/msgs"
}

@test "an ok node is its chip and count in plain text, and the hover its label, count and rows" {
  send main 99940 false '[]' "$(mknode done Done '"10"' "" ok "" 0 'ar-1 the chain doc' 'ar-2 <b>tags</b> & more')"
  run "$MODULE" done
  assert_success
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
  assert_equal "$(class)" ok
  run tip
  assert_line --index 0 "<b>Done</b>  10"
  assert_line --index 1 "ar-1 the chain doc"
  assert_line --index 2 "ar-2 &lt;b&gt;tags&lt;/b&gt; &amp; more"
  assert_line --index 3 "<span color='$D'>As of 03:45, hub bar on the lease holder</span>"
  grep -q -- "-t agents/+/summary/bar --retained-only" "$FX/sub.args"
}

@test "a warn count is amber with its why, and a count past 999 is shortened" {
  send main 99940 false '[]' "$(mknode inbox In '"1412"' "" warn "the oldest line is 3d old" 0)" \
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

@test "a stuck sub-count shows as xN beside the count" {
  send main 99940 false '[]' "$(mknode running R '"27"' "2 stuck" warn "2 runs stuck" 0)"
  run "$MODULE" running
  assert_equal "$(text)" "<span color='$D'>R</span> <span color='$Y'>27 x2</span>"
  run tip
  assert_line --index 0 "<b>Running</b>  27, 2 stuck"
}

@test "an unread count is a red -, never 0" {
  send main 99940 false '["gh pr list: rate limited"]' "$(mknode review CI null "" bad "gh could not be read" 0)"
  run "$MODULE" review
  assert_equal "$(text)" "<span color='$D'>CI</span> <span color='$R'>-</span>"
  assert_equal "$(class)" critical
  run tip
  assert_line --index 0 "<b>Review</b>  -"
  assert_output --partial "<span color='$Y'>Not all read: gh pr list: rate limited</span>"
}

@test "no document, a stale one, or no node for the state reads the chip word and ? in amber" {
  run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$D'>In</span> <span color='$Y'>?</span>"
  assert_equal "$(class)" warn
  assert_output --partial "no summary/bar on broker.test"
  rm -f "$CHAIN_CACHE"
  send main 99000 false '[]' "$(mknode inbox In '"5"' "" ok "" 0)"
  run "$MODULE" inbox
  assert_equal "$(text)" "<span color='$D'>In</span> <span color='$Y'>?</span>"
  assert_output --partial "summary/bar is 16m old"
  run "$MODULE" queued
  assert_equal "$(text)" "<span color='$D'>queued</span> <span color='$Y'>?</span>"
}

@test "the newest document wins over a former lease holder's retained copy" {
  send old 99000 false '[]' "$(mknode done Done '"1"' "" ok "" 0)"
  send main 99940 false '[]' "$(mknode done Done '"10"' "" ok "" 0)"
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
}

@test "the rows are capped to the bar channel's lines, the rest counted in +N more" {
  printf '[channel.bar]\nmax_lines = 8\nmax_line = 40\n' > "$FX/channels.toml"
  export COMMS_CHANNELS="$FX/channels.toml"
  send main 99940 false '[]' "$(mknode backlog Board '"13"' "" ok "" 5 r1 r2 r3 r4 r5 r6 r7 r8)"
  run "$MODULE" backlog
  run tip
  # 8 lines: the head, a blank, 3 rows, +N more, a blank, the as-of line.
  assert_line --index 1 "r1"
  assert_line --index 3 "r3"
  assert_line --index 4 "+10 more: click for the hub"
  refute_output --partial "r4"
}

@test "a stale chain says the inbox and board rows are from the snapshot" {
  send main 99940 true '[]' "$(mknode backlog Board '"13"' "" ok "" 0 r1)"
  run "$MODULE" backlog
  run tip
  assert_output --partial "From the fleet-bench snapshot of 06:00"
}

@test "the six chips share one broker read while it is young" {
  send main 99940 false '[]' "$(mknode inbox In '"5"' "" ok "" 0)" "$(mknode done Done '"10"' "" ok "" 0)"
  run "$MODULE" inbox
  run "$MODULE" done
  assert_equal "$(text)" "<span color='$D'>Done</span> 10"
  run wc -l < "$FX/sub.args"
  assert_output 1
}

@test "each chain module is gated on signal 10, registered, and an old key names its new one" {
  for s in inbox backlog queued running review done; do
    run sed -n "/\"custom\/chain-$s\": {/,/^    }/p" "$W/config.base"
    assert_output --partial "modules.sh gate custom/chain-$s \$HOME/.config/waybar/chain.sh $s"
    assert_output --partial '"signal": 10,'
    run grep -c "|custom/chain-$s\$" "$W/modules.registry"
    assert_output 1
  done
  XDG_CONFIG_HOME="$REPO_ROOT/.config" run "$W/modules.sh" toggle agents
  assert_failure 2
  assert_output --partial "renamed: agents is now session"
}
