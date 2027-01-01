#!/usr/bin/env bats
# projects.sh: the waybar projects chip. The bar is the icon, the agent rows not started (hub's `board`) and H, the one
# number about the human: Home's Needs you card from the retained agents/+/summary/overview, never the rows it
# holds up. The hover is Needs you and its split, a Sprint block when one runs, one row per project in flight (or with a
# window) with its running work by category under it, one line naming the rest, and the Board block:
# the six groups that add up to the total, why rows wait, agent and human rows per org, the 7d flow and each project's rows. What these pin:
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
  export FX="$BATS_TEST_TMPDIR" AGENT_MQTT_CONF=/nonexistent AGENT_MQTT_HOST=broker.test RETAINED_NOW=100060 TZ=UTC
  # The broker: $FX/projects.json is main's retained document (as_of 100000 unless it names one), then each
  # line of $FX/more as sent. A document that is not JSON goes out as it is, as a broken payload would.
  cat > "$SANDBOX/bin/mosquitto_sub" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FX/sub.args"
case "$*" in *summary/overview*) cat "$FX/needs"; exit 27 ;; esac
if [ -f "$FX/projects.json" ]; then
  doc="$(jq -c '.as_of //= 100000' "$FX/projects.json" 2>/dev/null)" || doc="$(cat "$FX/projects.json")"
  printf '{"topic":"agents/main/summary/projects","doc":%s}\n' "$doc"
fi
[ -f "$FX/more" ] && cat "$FX/more"
exit 27
STUB
  chmod +x "$SANDBOX/bin/mosquitto_sub"
  : > "$FX/needs"
  needs main 100000 0 ok
}

# needs <host> <as_of> <count> <level> [error]: one more host's overview with its Needs you card.
needs() {
  jq -cn --arg h "$1" --argjson at "$2" --arg n "$3" --arg lv "$4" --arg e "${5:-}" '{topic: "agents/\($h)/summary/overview",
    doc: {as_of: $at, rows: [], needs: {big: {role: "note", text: $n}, level: $lv, error: (if $e == "" then null else {role: "note", text: $e} end),
      parts: (if $n == "0" then [] else [{label: "Question", value: $n, level: $lv}] end),
      lists: [{head: "Oldest", rows: [{text: "Answer the <deploy> ask"}]}]}}}' >> "$FX/needs"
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
# and a board whose rows are all next, as many as the cards' rows add up to: the other groups are 0
# until a test sets them.
feed() {
  local errors="$1"
  shift
  printf '%s\n' "$@" | jq -s --argjson e "$errors" '{cards: ., unlinked: [], errors: $e,
      board: {open: ([.[].agent_tiers.board // 0] | add // 0), why: null, sorted: {as_of: 100000, started: 0,
        next: ([.[].agent_tiers.board // 0] | add // 0), planned: 0, scheduled: 0, human: 0, stuck: 0, ends_on_you: 0,
        reasons: [], dates: []}},
      board_human: 0, board_profiles: [], board_epics: 0}
    | .figures = (if $e == [] then {projects_in_flight: ([.cards[] | select(.in_flight)] | length),
        projects_lab_projects: (.cards | length), projects_sprints: ([.cards[] | select(.sprint_says != null)] | length)}
      else {} end)' > "$FX/projects.json"
}

text() { jq -r .text <<< "$output"; }
# The bar's counts: N:<next> P:<planned> S:<scheduled> H:<needs> [H's colour, green], the letters in the label colour ($L, grey unless a
# test sets a palette). H is the one number about the human: they asked for it back when #7773 dropped it, and for one
# number, not two (2026-12-30), so never drop it or put a second one beside it without their word.
L="#7f7f7f"
counts() {
  printf "<span color='$L'>N:</span>%s <span color='$L'>P:</span>%s <span color='$L'>S:</span>%s %s" "$1" "$2" "$3" "$(h "$4" "${5:-$G}")"
}
h() { printf "<span color='$L'>H:</span><span color='%s'>%s</span>" "$2" "$1"; }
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
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0)"
  assert_equal "$(class)" ok
  local want
  want="<b>Needs you</b>  0 to do
<span color='$D'>counted 03:46 on main; middle click for the list</span>

<b>Board</b>  0 open agent rows
<tt>  next$(sp 15)0
  planned$(sp 12)0
  scheduled$(sp 10)0
  waits on you$(sp 7)0</tt>
Worked on now: 0
Your own rows: 0, epics: 0

<b>Projects</b>  2 in flight, 7 total

<tt>web   <span color=\"$G\">2 running</span>  <span color=\"$Y\">1 waiting</span>  <span color=\"$G\">on track</span> 21/60 due 11-22
  dispatch 1, <span color=\"$D\">no epic 1</span>
game$(sp 13)<span color=\"$Y\">1 waiting</span>
shop$(sp 24)<span color=\"$R\">late</span> 130/250 due 11-22
zeta$(sp 24)<span color=\"$D\">parked</span> 1/10 due 11-22
ship$(sp 24)<span color=\"$R\">late</span> no window
Not running: done, base</tt>"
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
  jq '.figures = {projects_in_flight: 7, projects_lab_projects: 30, projects_sprints: 0}' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Projects</b>  7 in flight, 30 total"
}

@test "hub's errors show amber on the hover and the chip turns warn; the counts it then has no figure for read ? and -" {
  # An unread queue states no card (hub_core::projects::build): its state cell is a grey dash.
  feed '[{"role":"note","text":"agent-queue list: gone"}]' "$(card shop prod 13/25 4 1 0 none null | jq -c '.sprint_says = "v1 4/15" | .window = {version: "v1", delivered: 4, committed: 15}')"
  export PANGO_PALETTE="$BATS_TEST_TMPDIR/palette.css"
  echo '@define-color palette_accent #123456;' > "$PANGO_PALETTE"
  run "$MODULE"
  assert_equal "$(class)" warn
  L="#123456"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Projects</b>  - in flight, - total"
  assert_line "  shop  v1 4/15  <span color=\"$D\">-</span>"
  assert_output --partial "<span color=\"$Y\">error: agent-queue list: gone</span>"
  assert_output --partial "shop  <span color=\"$G\">1 running</span>  <span color=\"$D\">-</span> 13/25 due 11-22"
}

@test "no document on the broker reads ? in amber saying why, never blank" {
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span> $(h 0 "$G")"
  assert_equal "$(class)" warn
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_output --partial "no host sent a projects document on agents/+/summary/projects"
  grep -q -- "-t agents/+/summary/projects --retained-only" "$FX/sub.args"
}

@test "a document older than STALE_SECS reads ? with its age and host; one inside it reads" {
  feed '[]' "$(card web alpha - 5 1 0)"
  jq '.as_of = 99000' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span> $(h 0 "$G")"
  assert_output --partial "the newest projects document is 17m old (from main)"
  # NEGATIVE CONTROL: 15 minutes old is still read.
  jq '.as_of = 99160' "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0)"
}

@test "the newest as_of wins over another host's document, and a broken payload hides neither" {
  feed '[]' "$(card web alpha - 5 1 0)"
  jq -c '.board.sorted.next = 7 | .as_of = 99990' "$FX/projects.json" > "$FX/old"
  printf '{"topic":"agents/razer/summary/projects","doc":%s}\n' "$(cat "$FX/old")" > "$FX/more"
  echo '{"topic":"agents/hp/summary/projects","doc":not json}' >> "$FX/more"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0)"
  # NEGATIVE CONTROL: the other host's newer document wins.
  jq -c '.as_of = 100050' "$FX/old" > "$FX/f"
  printf '{"topic":"agents/razer/summary/projects","doc":%s}\n' "$(cat "$FX/f")" > "$FX/more"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 7 0 0 0)"
}

@test "no broker set reads ? and names the env file" {
  feed '[]' "$(card web alpha - 5 1 0)"
  AGENT_MQTT_HOST= run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span> $(h '?' "$Y")"
  assert_output --partial "no broker: AGENT_MQTT_HOST is unset"
  [ ! -f "$FX/sub.args" ]
}

@test "a payload that is not JSON reads ?, not green" {
  printf 'not json\n' > "$FX/projects.json"
  run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON ?</span> $(h 0 "$G")"
}

# A running sprint is hub's `sprint_says` (a sprint lock holds the open window): the hover leads with
# one line each and the bar shows only the board counts. Negative control: no card with sprint_says
# leaves no sprint lines.
@test "running sprints: one hover line each, the bar keeps only its counts" {
  sprint() { jq -c --arg v "$1" '.sprint_says = "\($v) 4/15 due 11-22, locked 18:05" | .window = {version: $v, delivered: 4, committed: 15}'; }
  feed '[]' "$(card game beta 4/15 9 1 0 | sprint v0.5.4)" "$(card shop prod 13/25 4 0 0)"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Sprint</b>"
  assert_line "  game  v0.5.4 4/15 due 11-22, locked 18:05  <span color=\"$G\">on track</span>"
  # NEGATIVE CONTROL
  feed '[]' "$(card game beta 4/15 9 1 0)"
  run "$MODULE"
  refute_output --partial "Sprint"
}

# The board figures are hub's: `board` (the total and dispatch's groups, the count every surface prints), `board_human`,
# the org table `board_profiles`, and each project row a card's `agent_tiers.board` with its `net7d_cell`, amber when hub says it
# grew; the flow is hub's `board_7d` in points. Negative control for a chip that recounts: a total
# that differs from the rows and orgs prints as sent.
@test "the board: the bar's next, planned, scheduled, human and stuck are hub's counts, they add up to the hover's open total, which leaves out the rows worked on now; it has each reason, the next dates, each org, the 7d flow and one row per project, the most first" {
  rows() { jq -c --argjson b "$1" --arg n "$2" --argjson g "$3" '.agent_tiers = {board: $b} | .net7d_cell = $n | .growing = $g'; }
  set_doc() { jq "$1" "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"; }
  feed '[]' "$(card web alpha - 5 1 0 | rows 12 -30 false)" "$(card a\&b dev - 2 0 0 | rows 140 +7 true)" \
    "$(card idle dev - 0 0 0 | rows 0 - false)"
  set_doc '.board = {open: 99, why: null, sorted: {as_of: 100000, started: 83, next: 2, planned: 20, scheduled: 18, human: 53, stuck: 6, ends_on_you: 62,
      reasons: [{group: "human", reason: "ask", says: "waiting on your answer", n: 53}, {group: "planned", reason: "row", says: "waiting on another row", n: 20}, {group: "stuck", reason: "gate", says: "on a gate that never clears", n: 6}],
      dates: [{project: "web", id: "w-1", title: "a <b> title that runs on well past the width the hover gives it", at: "12-31 09:00"}]}}
    | .board_human = 90 | .board_epics = 12
    | .board_profiles = [{profile: "bnb", agent: 100, human: 40}, {profile: "personal", agent: 60, human: 50}]
    | .board_7d = {in: 40, done: 50, dropped: 10, net: -20}'
  # NEGATIVE CONTROL: 53 rows wait on the human behind 47 things to do; the bar shows the 47.
  needs main 100010 47 warn
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 2 20 18 47 "$Y") <span color='$Y'>x6</span>"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  # The dropdown opens on the counts the bar shows, above the fold; the open rows close it.
  assert_line --index 0 "<b>Needs you</b>  47 to do"
  assert_line "<b>Board</b>  99 open agent rows"
  assert_equal "$(grep -o '^<b>[A-Za-z ]*' <<< "$output" | tr '\n' ' ')" "<b>Needs you <b>Board <b>Projects <b>Open rows "
  assert_line "<tt>  next$(sp 15)2"
  assert_line "  planned$(sp 11)20"
  assert_line "       9  of these end at a row that waits on you"
  assert_line "  scheduled$(sp 9)18"
  assert_line "    12-31 09:00  w-1  a &lt;b&gt; title that runs on well past the wi..."
  assert_line "  waits on you$(sp 6)53"
  assert_line "<span color=\"$Y\">  stuck$(sp 14)6</span>"
  assert_line "Worked on now: 83"
  assert_equal "$(grep -E '^(<tt>|<span[^>]*>)?  (next|planned|scheduled|waits on you|stuck) ' <<< "$output" | awk '{gsub(/<[^>]*>|[^0-9]/, ""); n += $0} END {print n}')" 99
  assert_line "      53  waiting on your answer"
  assert_line "      20  waiting on another row"
  assert_line "       6  on a gate that never clears</tt>"
  assert_line "Your own rows: 90, epics: 12"
  assert_line "<tt>  ORG        OPEN  HUMAN"
  assert_line "  bnb         100     40"
  assert_line "  personal     60     50</tt>"
  assert_line "  7d: net -20 pts (40 in, 50 done, 10 dropped)"
  assert_line "<tt>  PROJECT   OPEN  7D NET"
  # The name is padded as shown and escaped after, so an escaped name keeps its row aligned.
  assert_line "  a&amp;b        140      <span color=\"$Y\">+7</span>"
  assert_line "  web         12     -30</tt>"
  # A project with no rows on the board has no Board row.
  refute_output --partial "  idle "
  # The board grew: its flow line turns amber.
  set_doc '.board_7d.net = 5'
  run "$MODULE"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "  7d: net <span color=\"$Y\">+5</span> pts (40 in, 50 done, 10 dropped)"
}

# Groups dispatch could not sort read ?, never 0, and the hover says why; the total stays.
@test "the board: unsorted groups, an older hub's document and an unread feed each read ? in amber" {
  local q="<span color='$Y'>?</span>"
  set_doc() { jq "$1" "$FX/projects.json" > "$FX/f" && mv "$FX/f" "$FX/projects.json"; }
  feed '[]' "$(card web alpha - 5 1 0)"
  set_doc '.board_human = 90 | .board = {open: 182, sorted: null, why: "dispatch last sorted the rows 3h ago"}'
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "$q" "$q" "$q" 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Board</b>  182 open agent rows"
  assert_line "<tt>  next$(sp 15)?"
  assert_line "  <span color=\"$Y\">dispatch last sorted the rows 3h ago</span>"
  # A hub that predates the count sends no `board`.
  set_doc 'del(.board) | .board_backlog = 82'
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "$q" "$q" "$q" 0)"
  refute_output --partial 82
  # An unread board feed: every count is ?, with no org table and no flow.
  set_doc 'del(.board_human, .board_profiles, .board_epics, .board_7d)'
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts "$q" "$q" "$q" 0)"
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line "<b>Board</b>  ? open agent rows"
  assert_line "Your own rows: ?, epics: ?"
  refute_output --partial "ORG"
  refute_output --partial "Open rows"
  refute_output --partial "7d:"
}

@test "rows filed since dispatch are shown as unsorted beside the unchanged N P S H counts" {
  feed '[]'
  jq '.board = {open: 11, sorted: {as_of: 100000, next: 9, unsorted: 2, planned: 0, scheduled: 0, human: 0, stuck: 0, started: 0}}' "$FX/projects.json" > "$FX/new.json"
  mv "$FX/new.json" "$FX/projects.json"
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "$ICON $(counts 9 0 0 0)"
  assert_equal "$(jq -r .tooltip <<< "$output" | sed -n 's/^  unsorted *//p')" 2
}

@test "H is the Needs you card in its level's colour, its split in the hover and no copy of the list; the newest host wins past a broken payload" {
  feed '[]' "$(card web alpha - 5 1 0)"
  echo '{"topic":"agents/hp/summary/overview","doc":not json}' >> "$FX/needs"
  needs razer 50000 3 red
  needs main 100020 55 warn
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 55 "$Y")"
  assert_equal "$(class)" ok
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 0 "<b>Needs you</b>  55 to do"
  assert_line --index 1 "Question 55"
  refute_output --partial "deploy"
  grep -q -- "-t agents/+/summary/overview --retained-only" "$FX/sub.args"
}

@test "no Needs you card, or a stale one, reads H:? in amber saying why, and N, P and S still show" {
  feed '[]' "$(card web alpha - 5 1 0)"
  echo '{"topic":"agents/main/summary/overview","doc":{"as_of":100000,"rows":[]}}' > "$FX/needs"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 '?' "$Y")"
  assert_equal "$(class)" warn
  assert_output --partial "not read: no host sent a Needs you card"
  : > "$FX/needs"
  needs main 90000 55 warn
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 '?' "$Y")"
  assert_output --partial "167m old (from main)"
}

@test "a Needs you card that could not read every source says which, in amber, at 0 too" {
  feed '[]' "$(card web alpha - 5 1 0)"
  needs main 100020 0 warn "agent-ask could not be read"
  run "$MODULE"
  assert_equal "$(text)" "$ICON $(counts 0 0 0 0 "$Y")"
  assert_equal "$(class)" warn
  run bash -c 'jq -r .tooltip <<< "$1"' _ "$output"
  assert_line --index 0 "<b>Needs you</b>  0 to do"
  assert_line --index 1 "<span color='$Y'>not all read: agent-ask could not be read</span>"
}

@test "an exported broker wins over the env file's on both reads, H's and the board's" {
  feed '[]' "$(card web alpha - 5 1 0)"
  export AGENT_MQTT_CONF="$FX/mqtt.env"
  printf 'AGENT_MQTT_HOST=file.test\nAGENT_MQTT_PORT=1999\n' > "$AGENT_MQTT_CONF"
  AGENT_MQTT_PORT=1884 run "$MODULE"
  assert_equal "$(grep -c -- '-h broker.test -p 1884 ' "$FX/sub.args")" 2
  # NEGATIVE CONTROL: with none exported, both reads take the file's.
  : > "$FX/sub.args"
  AGENT_MQTT_HOST= run "$MODULE"
  assert_equal "$(grep -c -- '-h file.test -p 1999 ' "$FX/sub.args")" 2
}
