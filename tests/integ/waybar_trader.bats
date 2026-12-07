#!/usr/bin/env bats
# trader.sh: the waybar trader chip, the dry-run league at a glance from the trader exporter's
# series on Prometheus. What these pin: the bar is open trades across bots and bots in profit over
# bots; amber on a bot past its daily loss limit, a stopped bankroll or an ingest older than 2h; red
# while any bot reports dry_run 0, whatever else is amber; the hover names what coloured it and lists
# the top and bottom 3 bots by profit; Prometheus down or no bot series reads ?, never a blank chip.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/trader.sh"
  ICON=$'\uf201' # nf-fa-line_chart, as an escape so no editor can strip it
  G="#a6e34a" Y="#ffcc2f" R="#ef5734"
  export CC_PROM_URL=http://prom.test FX="$BATS_TEST_TMPDIR"
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
[ -n "${CURL_FAIL:-}" ] && exit 7
cat "$FX/prom.json"
STUB
  chmod +x "$SANDBOX/bin/curl"
}

# feed [<bot>:<open>:<profit>[:<dry_run>[:<breached>]]]... [bankroll=<0|1>] [ingest=<seconds>]
# Writes what the tagged query returns: one row per series, its family in the `s` label, then the
# open, in_profit and bots figures Prometheus computes.
feed() {
  python3 - "$FX/prom.json" "$@" <<'PY'
import json, sys
rows, ingest = [], "300"
def row(s, v, bot=None):
    m = {"s": s}
    if bot: m["bot"] = bot
    rows.append({"metric": m, "value": [0, str(v)]})
for a in sys.argv[2:]:
    if a.startswith("bankroll="): row("bankroll_breached", a.split("=")[1])
    elif a.startswith("ingest="): ingest = a.split("=")[1]
    else:
        p = a.split(":") + ["1", "0"]
        row("bot_open_trades", p[1], p[0]); row("bot_profit_pct", p[2], p[0])
        row("bot_dry_run", p[3], p[0]); row("watch_breached", p[4], p[0])
if ingest != "none": row("ingest_age_seconds", ingest)
# The figures Prometheus aggregates: count() of nothing returns no row, as the real query does.
bots = {r["metric"]["bot"]: r for r in rows if r["metric"].get("bot") and r["metric"]["s"].startswith("bot_")}
if bots:
    row("open", sum(float(r["value"][1]) for r in rows if r["metric"]["s"] == "bot_open_trades"))
    row("bots", len(bots))
    up = sum(1 for r in rows if r["metric"]["s"] == "bot_profit_pct" and float(r["value"][1]) > 0)
    if up: row("in_profit", up)
json.dump({"status": "success", "data": {"resultType": "vector", "result": rows}}, open(sys.argv[1], "w"))
PY
}

text() { jq -r .text <<< "$output"; }
tip() { jq -r .tooltip <<< "$output"; }
class() { jq -r .class <<< "$output"; }
icon() { printf "<span color='%s'>%s</span>" "$1" "$ICON"; }

@test "normal: open trades across bots and bots in profit over bots, green, ingest age in the hover" {
  feed alpha:2:3.5 beta:1:-1.25 gamma:0:0.4 bankroll=0 ingest=600
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "$(icon "$G") 3 2/3"
  assert_equal "$(class)" ok
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 0 "<b>Trader league</b>  3 open trades, 2 of 3 bots in profit"
  assert_line --index 1 "<span color='#7f7f7f'>ingest 10m old</span>"
  assert_line --index 2 "<tt>BOT      PROFIT  OPEN"
  assert_line --index 3 "alpha  <span color='$G'>  +3.50%</span>     2"
  assert_line --index 4 "gamma  <span color='$G'>  +0.40%</span>     0"
  assert_line --index 5 "beta   <span color='$R'>  -1.25%</span>     1</tt>"
}

@test "more than six bots: the hover shows the top 3 and the bottom 3 with the count between" {
  feed a:0:5 b:0:4 c:0:3 d:0:2 e:0:1 f:0:-1 g:0:-2 h:0:-3
  run "$MODULE"
  assert_equal "$(text)" "$(icon "$G") 0 5/8"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 3 --partial "a    "
  assert_line --index 5 --partial "c    "
  assert_line --index 6 "<span color='#7f7f7f'>2 more</span>"
  assert_line --index 7 --partial "f    "
  assert_line --index 9 --partial "h    "
  refute_output --partial "d    "
}

@test "a bot past its daily loss limit turns the chip amber and is named" {
  feed alpha:1:2 beta:0:-4:1:1
  run "$MODULE"
  assert_equal "$(text)" "$(icon "$Y") 1 1/2"
  assert_equal "$(class)" warn
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 1 "<span color='$Y'>past the daily loss limit: beta</span>"
}

@test "a stopped bankroll turns the chip amber" {
  feed alpha:1:2 bankroll=1
  run "$MODULE"
  assert_equal "$(class)" warn
  assert_output --partial "bankroll stopped"
}

@test "an ingest older than 2h turns the chip amber with its age; just under stays green" {
  feed alpha:1:2 ingest=7300
  run "$MODULE"
  assert_equal "$(text)" "$(icon "$Y") 1 1/1"
  assert_equal "$(class)" warn
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 1 "<span color='$Y'>ingest 2h01m old</span>"
  feed alpha:1:2 ingest=7200
  run "$MODULE"
  assert_equal "$(class)" ok
}

@test "no ingest age reported reads amber, never a fresh league" {
  feed alpha:1:2 ingest=none
  run "$MODULE"
  assert_equal "$(class)" warn
  assert_output --partial "ingest age not reported"
}

@test "a bot reporting dry_run 0 turns the chip red over any amber" {
  feed alpha:1:2:0 beta:0:-4:1:1 bankroll=1
  run "$MODULE"
  assert_equal "$(text)" "$(icon "$R") 1 1/2"
  assert_equal "$(class)" critical
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 1 "<span color='$R'>trading for real (dry_run 0): alpha</span>"
}

@test "Prometheus unreachable reads ? in amber with the reason, exit 0" {
  feed alpha:1:2
  CURL_FAIL=1 run "$MODULE"
  assert_success
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
  assert_equal "$(class)" warn
  assert_output --partial "cannot read http://prom.test"
}

@test "a watched name with no trader_bot series counts toward breaches, not toward the bots" {
  feed alpha:1:2 beta:0:-1
  python3 - "$FX/prom.json" <<'PY2'
import json, sys
d = json.load(open(sys.argv[1]))
d["data"]["result"].append({"metric": {"s": "watch_breached", "bot": "stock-x"}, "value": [0, "1"]})
json.dump(d, open(sys.argv[1], "w"))
PY2
  run "$MODULE"
  assert_equal "$(text)" "$(icon "$Y") 1 1/2"
  assert_output --partial "past the daily loss limit: stock-x"
}

# Negative control: a reachable Prometheus with no trader series is unknown, not an empty green league.
@test "no trader_bot series reads ? in amber" {
  feed bankroll=0
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
  assert_output --partial "no trader_bot_* series"
}
