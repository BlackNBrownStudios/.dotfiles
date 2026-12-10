#!/usr/bin/env bats
# projects.sh: the waybar projects chip. The bar is the icon, A: the Board count (hub's `board_backlog`, the
# chain's Board node) and H: the human sheets' rows; the hover is a Sprint block when one runs, one row per project in flight (or with a
# window) with its running work by category under it, one line naming the rest, and the Board block:
# agent and human rows per org, the agent split, the 7d flow and each project's rows. What these pin:
# the chip prints hub's numbers and computes none; it reads the retained agents/+/summary/projects (the
# lease holder's `hub projects --json`) and the newest as_of wins; no document, a stale one or no
# broker reads ? in amber, never blank; a name is escaped; hub's errors show amber on the hover.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/projects.sh"
  ICON=$'\uf0ae' # nf-fa-tasks, as an escape so no editor can strip it
  G="#a6e34a" Y="#ffcc2f" R="#ef5734" D="#7f7f7f"
  export FX="$BATS_TEST_TMPDIR" AGENT_MQTT_CONF=/nonexistent AGENT_MQTT_HOST=broker.test RETAINED_NOW=100060
  # The broker: $FX/projects.json is main's retained document (as_of 100000 unless it names one), then each
  # line of $FX/more as sent. A document that is not JSON goes out as it is, as a broken payload would.
  cat > "$SANDBOX/bin/mosquitto_sub" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FX/sub.args"
if [ -f "$FX/projects.json" ]; then
  doc="$(jq -c '.as_of //= 100000' "$FX/projects.json" 2>/dev/null)" || doc="$(cat "$FX/projects.json")"
  printf '{"topic":"agents/main/summary/projects","doc":%s}\n' "$doc"
fi
[ -f "$FX/more" ] && cat "$FX/more"
exit 27
STUB
  chmod +x "$SANDBOX/bin/mosquitto_sub"
}

# card <name> <stage> <delivered/committed|-> <open> <running> <waiting> [state] [level] [areas]:
# "-" is no open window; the state defaults to hub's words for a window (on track) or none (flow,
# no hue), "none" is no state, "null" level is grey; areas is hub's running_areas JSON.
card() {
  jq -cn --arg n "$1" --arg s "$2" --arg w "$3" --argjson o "$4" \
    --argjson r "$5" --argjson q "$6" --arg st "${7:-}" --arg lv "${8:-}" --argjson a "${9:-[]}" \
    '(if $w == "-" then [0, 0] else $w | split("/") | map(tonumber) end) as [$d, $c]
     | {name: $n, stage: $s, progress: {open: $o},
      state: (if $st == "none" then "" elif $st != "" then $st elif $w == "-" then "flow" else "on track" end),
      state_level: (if $lv == "null" then null elif $lv != "" then $lv elif $w == "-" then null else "ok" end),
      window: (if $w == "-" then null else {delivered: $d, committed: $c} end),
      window_says: (if $w == "-" then "no window" else "\($w) due 11-22" end),
      window_share: (if $w == "-" then null else ($d * 100 / $c | floor) end),
      running: [range($r) | {slug: "x"}], running_areas: $a, waiting: $q, in_flight: ($r > 0 or $q > 0)}'
}

sp() { printf '%*s' "$1" ''; }

# feed <errors-json> <card...>: hub's answer, cards in hub's order, with the Projects card figures
# hub-core sends with them (none on a partial read, as widget_doc::figures drops a failed card's)
# and the board total as its cards' rows add up (projects::gather's `board_open`), every row
# waiting: the split's other figures are 0 until a test sets them.
feed() {
  local errors="$1"
  shift
  printf '%s\n' "$@" | jq -s --argjson e "$errors" '{cards: ., unlinked: [], errors: $e,
      board_open: ([.[].agent_tiers.board // 0] | add // 0), board_human: 0, board_profiles: [],
      board_running: 0, board_queued: 0, board_epics: 0}
    | .board_waiting = .board_open | .board_backlog = .board_open
    | .figures = (if $e == [] then {projects_in_flight: ([.cards[] | select(.in_flight)] | length),
        projects_headline: (.cards | length), projects_sprints: ([.cards[] | select(.sprint_says != null)] | length)}
      else {} end)' > "$FX/projects.json"
}

text() { jq -r .text <<< "$output"; }
# The bar's counts: A:<agent> H:<human> in the label colour ($L, grey unless a test sets a palette).
L="#7f7f7f"
counts() { printf "<span color='%s'>A:</span>%s <span color='%s'>H:</span>%s" "$L" "$1" "$L" "$2"; }
class() { jq -r .class <<< "$output"; }

@test "a row per project in flight in hub's order, its areas under it; a window keeps a row and says its state in its hue; the rest are one line" {
  feed '[]' \
    "$(card web alpha 21/60 5 2 1 '' '' '[{"area":"dispatch","n":1},{"area":"no epic","n":1}]')" \
    "$(card game dev - 9 0 1)" \
    "$(card shop prod 130/250 4 0 0 late bad)" \
    "$(card zeta draft 1/10 3 0 0 parked null)" \
    "$(card done prod - 0 0 0)" \
    "$(card base dev - 2 0 0 idle warn)" \
    "$(card ship beta - 2 0 0 late bad)"
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "$ICON $(counts 0 0)"
  assert_equal "$(class)" ok
  local want
  want="<b>Projects</b>  2 in flight, 7 total

<tt>web   <span color=\"$G\">2 running</span>  <span color=\"$Y\">1 waiting</span>  <span color=\"$G\">on track</span> 21/60 due 11-22
  dispatch 1, <span color=\"$D\">no epic 1</span>
game$(sp 13)<span color=\"$Y\">1 waiting</span>
shop$(sp 24)<span color=\"$R\">late</span> 130/250 due 11-22
zeta$(sp 24)<span color=\"$D\">parked</span> 1/10 due 11-22
ship$(sp 24)<span color=\"$R\">late</span> no window
Not running: done, base</tt>

<b>Board</b>  0 agent backlog, 0 human
  open 0: running 0, queued 0, waiting 0; epics 0"
  assert_equal "$(jq -r .tooltip <<< "$output")" "$want"
  # NEGATIVE CONTROL: a project in flow says no state and no window; only the late one with no
  # window says it, as the cause.
  assert_equal "$(grep -o 'no window' <<< "$output" | wc -l)" 1
  refute_output --partial "flow"
}

@test "past four systems the areas line says +N more, and no epic stays last" {
  feed '[]' "$(card web alpha - 5 9 0 '' '' '[{"area":"a","n":3},{"area":"b","n":2},{"area":"c","n":1},{"area":"d","n":1},{"area":"e","n":1},{"area":"no epic","n":1}]')"
  run "$MODULE"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "  a 3, b 2, c 1, d 1, +1 more, <span color=\"$D\">no epic 1</span></tt>"
}

@test "a project name is escaped for Pango" {
  feed '[]' "$(card 'a<b&c' alpha - 1 1 0)"
  run "$MODULE"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_output --partial "<tt>a&lt;b&amp;c  <span color=\"$G\">1 running</span>"
}

# Negative control for a chip that recounts: the numbers are hub-core's figures as sent, so
# figures that differ from the cards print as sent.
@test "the counts are the Projects card figures, never a count of the cards" {
  feed '[]' "$(card web alpha 21/60 5 2 1)" "$(card shop prod 13/25 4 0 0)"
  jq '.figures = {projects_in_flight: 7, projects_headline: 30, projects_sprints: 0}' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 0 "<b>Projects</b>  7 in flight, 30 total"
}

@test "hub's errors show amber on the hover and the chip turns warn; the counts it then has no figure for read ? and -" {
  # An unread queue states no card (hub_core::projects::build): its state cell is a grey dash.
  feed '[{"role":"note","text":"agent-queue list: gone","full":"agent-queue list: gone"}]' "$(card shop prod 13/25 4 1 0 none null | jq -c '.sprint_says = "v1 4/15" | .window = {version: "v1", delivered: 4, committed: 15}')"
  export PANGO_PALETTE="$BATS_TEST_TMPDIR/palette.css"
  echo '@define-color palette_accent #123456;' > "$PANGO_PALETTE"
  run "$MODULE"
  assert_equal "$(class)" warn
  L="#123456"
  assert_equal "$(text)" "$ICON $(counts 0 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 0 "<b>Projects</b>  - in flight, - total"
  assert_line "  shop  v1 4/15  <span color=\"$D\">-</span>"
  assert_output --partial "<span color=\"$Y\">error: agent-queue list: gone</span>"
  assert_output --partial "shop  <span color=\"$G\">1 running</span>  <span color=\"$D\">-</span> 13/25 due 11-22"
}

@test "no document on the broker reads ? in amber saying why, never blank" {
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
  assert_equal "$(class)" warn
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_output --partial "no host sent a projects document on agents/+/summary/projects"
  grep -q -- "-t agents/+/summary/projects --retained-only" "$FX/sub.args"
}

@test "a document older than STALE_SECS reads ? with its age and host; one inside it reads" {
  feed '[]' "$(card web alpha - 5 1 0)"
  jq '.as_of = 99000' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
  assert_output --partial "the newest projects document is 17m old (from main)"
  # NEGATIVE CONTROL: 15 minutes old is still read.
  jq '.as_of = 99160' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0)"
}

@test "the newest as_of wins over another host's document, and a broken payload hides neither" {
  feed '[]' "$(card web alpha - 5 1 0)"
  jq -c '.board_backlog = 7 | .as_of = 99990' "$FX/projects.json" > "$FX/old"
  printf '{"topic":"agents/razer/summary/projects","doc":%s}\n' "$(cat "$FX/old")" > "$FX/more"
  echo '{"topic":"agents/hp/summary/projects","doc":not json}' >> "$FX/more"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0)"
  # NEGATIVE CONTROL: the other host's newer document wins.
  jq -c '.as_of = 100050' "$FX/old" > "$FX/f"
  printf '{"topic":"agents/razer/summary/projects","doc":%s}\n' "$(cat "$FX/f")" > "$FX/more"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 7 0)"
}

@test "no broker set reads ? and names the env file" {
  feed '[]' "$(card web alpha - 5 1 0)"
  AGENT_MQTT_HOST= run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
  assert_output --partial "no broker: AGENT_MQTT_HOST is unset"
  [ ! -f "$FX/sub.args" ]
}

@test "a payload that is not JSON reads ?, not green" {
  printf 'not json\n' > "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span>"
}

# A running sprint is hub's `sprint_says` (a sprint lock holds the open window): the hover leads with
# one line each and the bar shows only the board counts. Negative control: no card with sprint_says
# leaves no sprint lines.
@test "running sprints: one hover line each, the bar keeps only its counts" {
  sprint() { jq -c --arg v "$1" '.sprint_says = "\($v) 4/15 due 11-22, locked 18:05" | .window = {version: $v, delivered: 4, committed: 15}'; }
  feed '[]' "$(card game beta 4/15 9 1 0 | sprint v0.5.4)" "$(card shop prod 13/25 4 0 0)"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Sprint</b>"
  assert_line "  game  v0.5.4 4/15 due 11-22, locked 18:05  <span color=\"$G\">on track</span>"
  # NEGATIVE CONTROL
  feed '[]' "$(card game beta 4/15 9 1 0)"
  run "$MODULE"
  refute_output --partial "Sprint"
}

# The board figures are hub's: A: is `board_backlog` (the chain's Board node, never `board_open`), H: `board_human`, the org table `board_profiles`,
# and each project row a card's `agent_tiers.board` with its `net7d_cell`, amber when hub says it
# grew; the flow is hub's `board_7d` in points. Negative control for a chip that recounts: a total
# that differs from the rows and orgs prints as sent.
@test "the board: A: and H: are hub's totals, the hover has each org, the agent split, the 7d flow and one row per project, the most first" {
  rows() { jq -c --argjson b "$1" --arg n "$2" --argjson g "$3" '.agent_tiers = {board: $b} | .net7d_cell = $n | .growing = $g'; }
  feed '[]' "$(card web alpha - 5 1 0 | rows 12 -30 false)" "$(card a\&b dev - 2 0 0 | rows 140 +7 true)" \
    "$(card idle dev - 0 0 0 | rows 0 - false)"
  jq '.board_open = 616 | .board_backlog = 160 | .board_human = 90 | .board_running = 20 | .board_queued = 30 | .board_waiting = 110 | .board_epics = 12
    | .board_profiles = [{profile: "bnb", agent: 100, human: 40}, {profile: "personal", agent: 60, human: 50}]
    | .board_7d = {in: 40, done: 50, dropped: 10, net: -20}' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 160 90)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Board</b>  160 agent backlog, 90 human"
  assert_line "<tt>  ORG        OPEN  HUMAN"
  assert_line "  bnb         100     40"
  assert_line "  personal     60     50</tt>"
  assert_line "  open 616: running 20, queued 30, waiting 110; epics 12"
  assert_line "  7d: net -20 pts (40 in, 50 done, 10 dropped)"
  assert_line "<tt>  PROJECT   OPEN  7D NET"
  # The name is padded as shown and escaped after, so an escaped name keeps its row aligned.
  assert_line "  a&amp;b        140      <span color=\"$Y\">+7</span>"
  assert_line "  web         12     -30</tt>"
  # A project with no rows on the board has no Board row.
  refute_output --partial "  idle "
  # The board grew: the agent count turns amber on the bar.
  jq '.board_7d.net = 5' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "<span color='$Y'>160</span>" 90)"
  # A document with no `board_backlog` (an unread snapshot, or a hub that predates it): A:? alone, the human rows stay.
  jq 'del(.board_backlog)' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "<span color='$Y'>?</span>" 90)"
  # An unread board feed: A:? H:? in amber, ? in the hover, no org table and no flow.
  jq 'del(.board_open, .board_backlog, .board_human, .board_profiles, .board_waiting, .board_running, .board_queued, .board_epics, .board_7d)' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "<span color='$Y'>?</span>" "<span color='$Y'>?</span>")"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Board</b>  ? agent backlog, ? human"
  assert_line "  open ?: running ?, queued ?, waiting ?; epics ?"
  refute_output --partial "ORG"
}
