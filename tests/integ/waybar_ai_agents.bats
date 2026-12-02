#!/usr/bin/env bats
# ai_agents.sh: the waybar agents chip, the one overview of live agent sessions. The bar is the fleet
# total and two counts, hub-core's Sessions card figures (~ working amber, a check mark ready green)
# after a robot coloured by fleet health; what needs you is custom/needs, not this chip. The hover opens
# with one sentence (waiting, stuck, working, as of when), then any warning, then the Machines block and
# Waiting, Stuck and Working sections from the summary/bar topic (`hub bar --json`), each row named by
# project and task and ending in its model and host, filled to the bar channel's line cap in that order, a
# line counting what was cut, and one for what is ready to close. What these pin: the bar is three numbers
# whatever the fleet's size; counts are the published card figures, and names and the Machines figures
# come from summary/bar; counts nobody publishes read ?
# and a missing or old topic is one amber line with the counts still shown; a stale textfile is named
# once (red only when every file is stale); the hover fits the bar channel and comms-lint fails one that
# does not.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/ai_agents.sh"
  ICON=$'\U000f06a9' CK=$'✓' # as escapes so no editor can strip them
  G="#a6e34a" Y="#ffcc2f" R="#ef5734"
  D="#7f7f7f"
  # bar <health colour> <total> [<colour>:<glyph><n> ...]: the chip text, each part as the bar paints it.
  bar() {
    local out p
    out="$(printf "<span color='%s'>%s</span> %s" "$1" "$ICON" "$2")"
    shift 2
    for p in "$@"; do out+="  <span color='${p%%:*}'>${p#*:}</span>"; done
    printf '%s' "$out"
  }
  export CC_PROM_URL=http://prom.test FX="$BATS_TEST_TMPDIR" AGENTS_NOW=100000 TZ=UTC
  export AGENT_MQTT_HOST=mqtt.test MQTT_SUB_FIXTURE="$BATS_TEST_TMPDIR/bar.json"
  export COMMS_CHANNELS="$REPO_ROOT/.config/comms-lint/channels.toml"
  cat > "$SANDBOX/bin/curl" <<'STUB'
#!/usr/bin/env bash
[ -n "${CURL_FAIL:-}" ] && exit 7
printf '%s\n' "$*" >> "$FX/curl.args"
cat "$FX/prom.json"
STUB
  chmod +x "$SANDBOX/bin/curl"
}

# feed [target=BUCKET:age[:idle] ...] [mtime=<age s>|mtime=-] [stale=<age s>] [nofigs] [conflict]
# -> Prometheus's answer: hub-core's Sessions card figures as summary/cards carries them (the fixture's
# card: one session per target, so headline, working, need_you, stalled, ready_to_close, chat and other are the
# targets' buckets counted here, the card's own arithmetic, which hub-core's tests pin), and
# fleet_sessions.prom written 60s ago unless mtime says otherwise. nofigs publishes no figure, conflict a
# second live topic that disagrees. stale= adds a second, host-less fleet_sessions.prom of that age on
# another instance (the leftover on razer-laptop).
feed() {
  python3 - "$FX/prom.json" "$@" <<'PY'
import json, sys
res, mtime, figs, conflict = [], 60, {"headline": 0, "working": 0, "need_you": 0, "stalled": 0, "ready_to_close": 0, "chat": 0, "other": 0}, False
for a in sys.argv[2:]:
    if a == "nofigs":
        figs = None
        continue
    if a == "conflict":
        conflict = True
        continue
    k, v = a.split("=", 1)
    if k == "mtime":
        mtime = None if v == "-" else int(v)
        continue
    if k == "stale":
        res.append({"metric": {"__name__": "node_textfile_mtime_seconds", "instance": "10.0.0.9:9100",
                               "file": "/var/lib/node-exporter-textfile/fleet_sessions.prom"},
                    "value": [0, str(100000 - int(v))]})
        continue
    b = v.split(":")[0]
    if figs is not None:
        figs["headline"] += 1
        figs[{"WORKING": "working", "NEEDS": "need_you", "STALLED": "stalled", "DONE": "ready_to_close",
              "LANDED": "ready_to_close", "CHAT": "chat"}.get(b, "other")] += 1
for n, v in (figs or {}).items():
    for topic in ("agents_h_summary_cards",) + (("agents_i_summary_cards",) if conflict else ()):
        res.append({"metric": {"__name__": "mqtt_figures_sessions_" + n, "topic": topic},
                    "value": [0, str(v + (1 if topic.startswith("agents_i") else 0))]})
if mtime is not None:
    res.append({"metric": {"__name__": "node_textfile_mtime_seconds", "host": "h1",
                           "file": "/var/lib/node_exporter/textfile/fleet_sessions.prom"},
                "value": [0, str(100000 - mtime)]})
json.dump({"status": "success", "data": {"result": res}}, open(sys.argv[1], "w"))
PY
}

# barfeed [age=<s>] [err=<text>] [host=<json>] ['BUCKET|project|task|why|idle|target[|host|runs_on]' ...]
# -> the retained summary/bar message, `hub bar --json` built <age> seconds ago (60 by default), sessions
# in the order given (hub-core sorts them), and one `.hosts` entry per host= (a hub-core BarHost; spaces
# and models default to []). why is the reason, or the activity of a WORKING row; an empty idle is null;
# a row with no host or runs_on leaves the field out, as a document from before they existed. `barfeed -`
# leaves no message on the broker.
barfeed() {
  python3 - "$MQTT_SUB_FIXTURE" "$@" <<'PY'
import json, os, sys
path, args = sys.argv[1], sys.argv[2:]
if args == ["-"]:
    os.path.exists(path) and os.remove(path)
    sys.exit()
doc = {"as_of": 100000 - 60, "sessions": [], "ready": {"total": 0, "urgent": 0, "high": 0, "items": []},
       "candidates": [], "drain": None, "hosts": [], "errors": []}
for a in args:
    if a.startswith("age="): doc["as_of"] = 100000 - int(a[4:]); continue
    if a.startswith("err="): doc["errors"].append(a[4:]); continue
    if a.startswith("host="):
        doc["hosts"].append({"spaces": [], "models": [], "stuck": 0, "max_live": None, "free": None, **json.loads(a[5:])})
        continue
    b, proj, task, why, idle, target, *rest = a.split("|")
    row = {"bucket": b, "project": proj, "task": task,
        "reason": "" if b == "WORKING" else why, "activity": why if b == "WORKING" else "idle",
        "target": target, "item": "", "pr": None, "pr_state": "", "ci": "",
        "idle_min": int(idle) if idle else None, "done": b in ("DONE", "LANDED")}
    if rest: row["host"], row["runs_on"] = rest
    doc["sessions"].append(row)
json.dump(doc, open(path, "w"))
PY
}

text() { jq -r .text <<< "$output"; }
class() { jq -r .class <<< "$output"; }
tip() { jq -r .tooltip <<< "$output"; }
# plain: the hover as the human reads it, markup dropped and entities undone (pango_ansi, NO_COLOR).
plain() { jq -r .tooltip <<< "$output" | (. "$REPO_ROOT/.config/waybar/pango.sh"; NO_COLOR=1 pango_ansi); }

@test "the bar is the total, then every non-zero part, so the parts add up to it" {
  feed hub/dotfiles:1=WORKING:30 hub/dotfiles:2=NEEDS:90:20 lab/uc-agent-1:1=WORKING:10 \
    lab/uc-agent-2:1=LANDED:300 lab/uc-agent-3:1=DONE:400 lab/uc-agent-4:1=PARKED:50 hub/dotfiles:5=CHAT:70
  run "$MODULE"
  assert_success
  assert_equal "$(text)" "$(bar "$G" 7 "$Y:~2" "$Y:!1" "$G:${CK}2" "$D:c1" "$D:+1")"
  assert_equal "$(class)" ok
  local args=() i
  for i in $(seq 1 40); do args+=("lab/uc-agent-1$i:1=WORKING:5"); done
  feed "${args[@]}"
  run "$MODULE"
  # Negative control: a part at 0 is not on the bar.
  assert_equal "$(text)" "$(bar "$G" 40 "$Y:~40")"
}

@test "the hover opens with waiting, stuck and working from Prometheus, the Machines block, then a section per stage named by task" {
  feed hub/dotfiles:1=WORKING:30:3 hub/dotfiles:2=NEEDS:90:20 lab/uc-agent-1:1=WORKING:10:4 \
    lab/uc-agent-2:1=DONE:400 lab/uc-agent-9:1=STALLED:200:80 razer@lab/dotfiles-agent-4:1=CHAT:300
  barfeed 'host={"name":"cachyos-x8664-main","live":4,"spaces":[{"name":"lab","n":2},{"name":"hub","n":2}],"models":[{"name":"opus","n":2},{"name":"codex","n":1},{"name":"trainee:qwen","n":1}]}' \
    'host={"name":"razer-laptop","live":2,"spaces":[{"name":"lab","n":2}],"models":[{"name":"sonnet","n":1},{"name":"-","n":1}],"stuck":1,"max_live":7,"free":5}' \
    'NEEDS|dotfiles|retire the CI governor|1 pending ask(s)|20|hub/dotfiles:2|cachyos-x8664-main|opus' \
    'STALLED|playground|chip art pass|PR #3076 CI red|80|razer-laptop@lab/unity-core-playground-agent-12:1|razer-laptop|sonnet' \
    'WORKING|dotfiles|one export for hub cards|Bash: run bats tests|3|hub/dotfiles:1|cachyos-x8664-main|trainee:qwen' \
    'WORKING|playground|move SaveWrites|testing|4|lab/uc-agent-1:1|cachyos-x8664-main|codex' \
    'DONE|playground|chain wiring||400|lab/uc-agent-2:1|cachyos-x8664-main|opus' \
    'CHAT|dotfiles|chat||300|razer@lab/dotfiles-agent-4:1|razer-laptop|-'
  run "$MODULE"
  assert_success
  run tip
  assert_output "<b>Sessions:</b> 6 = <span color='$Y'>2 working</span>, <span color='$Y'>1 waiting on you</span>, <span color='$Y'>1 stuck</span>, <span color='$G'>1 ready to close</span>, <span color='$D'>1 chat</span>. Rows as of 03:45.

<b>Machines</b>
<tt>  cachyos-x8664-main    4  lab 2, hub 2       opus 2  codex 1  trainee:qwen 1
  razer-laptop          2  5 of 7 slots free  sonnet 1  - 1                    <span color='$Y'>1 stuck</span></tt>

<b><span color='$Y'>Waiting</span></b>  1
<tt>  dotfiles    retire the CI governor                                 1 pending ask(s)      20m     opus          cachyos</tt>

<b><span color='$Y'>Stuck</span></b>  1
<tt>  playground  chip art pass                                          PR #3076 CI red       1h20m   sonnet        razer</tt>

<b>Working</b>  2
<tt>  dotfiles    one export for hub cards                               Bash: run bats tests  3m      trainee:qwen  cachyos
  playground  move SaveWrites                                        testing               4m      codex         cachyos</tt>

Ready to close 1 (1 done); also 1 chat"
}

# hub-core sends a worker's note: why it takes no session, last boot, firing alerts, 7-day failure rate.
# It prints as one line under the machine, and counts against the cap like the machine's own line.
@test "a worker's note is the line under its machine, and a machine with no note has none" {
  feed hub/a:1=WORKING:30:3
  barfeed 'host={"name":"cachyos-x8664-main","live":1,"models":[{"name":"opus","n":1}]}' \
    'host={"name":"razer-laptop","live":0,"models":[],"max_live":15,"free":15,"note":"HostDownUnexplained firing, 34 of 447 sessions failed in 7d (7.6%), booted 3h ago"}' \
    'WORKING|dotfiles|a task|busy|3|hub/a:1|cachyos-x8664-main|opus'
  run "$MODULE"
  run plain
  assert_line --regexp '^  cachyos-x8664-main +1  '
  assert_line --regexp '^  razer-laptop +0  15 of 15 slots free'
  # The note is the line right under its machine; the machine with none has no second line.
  assert_equal "$(printf '%s\n' "$output" | grep -A1 '^  razer-laptop' | tail -n 1)" "    HostDownUnexplained firing, 34 of 447 sessions failed in 7d (7.6%), booted 3h ago"
  assert_equal "$(printf '%s\n' "$output" | grep -c '^    HostDownUnexplained')" 1
}

# Negative control for the slots: hub-core leaves a worker's max_live and free null when the dispatch
# snapshot is stale and names it in errors; the line then shows the worker's spaces, never old slots.
@test "a stale hosts snapshot drops the worker's slots for its spaces, and the hover names the snapshot" {
  feed razer@lab/dotfiles-agent-4:1=WORKING:30:3
  barfeed 'err=dispatch hosts: the snapshot was written 2h ago, so the workers'"'"' slots are not shown' \
    'host={"name":"razer-laptop","live":1,"spaces":[{"name":"lab","n":1}],"models":[{"name":"opus","n":1}]}' \
    'WORKING|dotfiles|a task|busy|3|razer-laptop@lab/dotfiles-agent-4:1|razer-laptop|opus'
  run "$MODULE"
  run plain
  assert_line --index 1 --partial "Session detail incomplete: dispatch hosts: the snapshot was written 2h ago"
  assert_line "  razer-laptop    1  lab 1  opus 1"
  refute_output --partial "slots free"
}

# hub-core sends runs_on "-" before a session's first turn; a document from before the field existed
# has none. Neither is ever filled in with a guess.
@test "a session with no model yet shows -, and a row with no host or model has no host tag" {
  feed hub/a:1=WORKING:30:3 hub/b:1=WORKING:30:4
  barfeed 'WORKING|dotfiles|fresh session|busy|3|hub/a:1|cachyos-x8664-main|-' 'WORKING|dotfiles|old document|busy|4|hub/b:1'
  run "$MODULE"
  run plain
  assert_line --regexp '^  dotfiles  fresh session +busy  3m      -  cachyos$'
  assert_line --regexp '^  dotfiles  old document +busy  4m      -$'
  refute_output --partial "Machines"
}

# The Machines lines are in the bar channel's cap: with a heading and two machines, four fewer stage rows.
@test "the Machines block counts against the line cap, so the hover still fits it" {
  printf '[channel.bar]\nmax_lines = 14\nmax_line = 120\n' > "$BATS_TEST_TMPDIR/channels.toml"
  local rows=() args=() i
  for i in $(seq 1 20); do rows+=("WORKING|dotfiles|task w$i|busy|$i|hub/w$i:1|cachyos-x8664-main|opus"); args+=("hub/w$i:1=WORKING:5"); done
  feed "${args[@]}"
  barfeed 'host={"name":"cachyos-x8664-main","live":19,"models":[{"name":"opus","n":19}]}' \
    'host={"name":"razer-laptop","live":1,"models":[{"name":"opus","n":1}],"max_live":7,"free":6}' "${rows[@]}"
  COMMS_CHANNELS="$BATS_TEST_TMPDIR/channels.toml" run "$MODULE"
  run tip
  assert_equal "$(printf '%s\n' "$output" | wc -l)" 14
  assert_output --partial "6 of 7 slots free"
  assert_output --partial "task w6 "
  refute_output --partial "task w7 "
  assert_line "+14 more working: click for every session (agent-panel)"
}

@test "rows fill to the bar channel's line cap, waiting and stuck first, and a last line counts what was cut" {
  printf '[channel.bar]\nmax_lines = 12\nmax_line = 120\n' > "$BATS_TEST_TMPDIR/channels.toml"
  local rows=() args=() i
  for i in $(seq 1 20); do rows+=("WORKING|dotfiles|task w$i|busy|$i|hub/w$i:1"); args+=("hub/w$i:1=WORKING:5"); done
  rows+=("NEEDS|dotfiles|task n1|ask|9|lab/n1:1" "NEEDS|dotfiles|task n2|ask|8|lab/n2:1" "STALLED|dotfiles|task s1|conflict|90|lab/s1:1")
  feed "${args[@]}" lab/n1:1=NEEDS:30 lab/n2:1=NEEDS:30 lab/s1:1=STALLED:90
  barfeed "${rows[@]}"
  COMMS_CHANNELS="$BATS_TEST_TMPDIR/channels.toml" run "$MODULE"
  run tip
  # bats drops blank lines from $lines; the cap counts them, as the tooltip draws them
  assert_equal "$(printf '%s\n' "$output" | wc -l)" 12
  assert_output --partial "task n1"
  assert_output --partial "task n2"
  assert_output --partial "task s1"
  assert_output --partial "task w1 "
  refute_output --partial "task w2 "
  assert_line "+19 more working: click for every session (agent-panel)"
}

# Review finding: more machines than the cap leaves are cut too, and the cut line counts them.
@test "more machines than the cap leaves are cut, and the cut line counts them beside the stage rows" {
  printf '[channel.bar]\nmax_lines = 8\nmax_line = 120\n' > "$BATS_TEST_TMPDIR/channels.toml"
  local hosts=() i
  for i in $(seq 1 9); do hosts+=("host={\"name\":\"m$i\",\"live\":1,\"models\":[{\"name\":\"opus\",\"n\":1}]}"); done
  feed hub/w1:1=WORKING:5
  barfeed "${hosts[@]}" 'WORKING|dotfiles|work 1|busy|1|hub/w1:1|m1|opus'
  COMMS_CHANNELS="$BATS_TEST_TMPDIR/channels.toml" run "$MODULE"
  run tip
  assert_equal "$(printf '%s\n' "$output" | wc -l)" 8
  assert_output --partial "  m2    1    opus 1"
  refute_output --partial "  m3 "
  assert_line "+7 more machines, 1 more working: click for every session (agent-panel)"
}

@test "a stage cut to no rows keeps its heading and count, and the cut line names each stage" {
  printf '[channel.bar]\nmax_lines = 8\nmax_line = 120\n' > "$BATS_TEST_TMPDIR/channels.toml"
  local rows=() i
  for i in $(seq 1 5); do rows+=("NEEDS|dotfiles|need $i|ask|$i|lab/n$i:1"); done
  rows+=("WORKING|dotfiles|work 1|busy|1|hub/w1:1")
  feed lab/n1:1=NEEDS:30 hub/w1:1=WORKING:5
  barfeed "${rows[@]}"
  COMMS_CHANNELS="$BATS_TEST_TMPDIR/channels.toml" run "$MODULE"
  run tip
  assert_line "<b>Working</b>  1"
  refute_output --partial "work 1"
  assert_line "+3 more waiting, 1 more working: click for every session (agent-panel)"
}

@test "no summary/bar is one amber line, and the counts still show" {
  feed hub/dotfiles:2=NEEDS:90:20 lab/uc-agent-1:1=WORKING:10
  barfeed -
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$G" 2 "$Y:~1" "$Y:!1")"
  run tip
  assert_output "<b>Sessions:</b> 2 = <span color='$Y'>1 working</span>, <span color='$Y'>1 waiting on you</span>.
<span color='$Y'>No session detail: no summary/bar on mqtt.test</span>"
}

@test "an old summary/bar says how old in amber and lists no rows from it" {
  feed hub/dotfiles:2=NEEDS:90:20
  barfeed age=900 'NEEDS|dotfiles|stale task|ask|20|hub/dotfiles:2'
  run "$MODULE"
  run tip
  assert_line --index 1 --partial "<span color='$Y'>No session detail: summary/bar is 15m old"
  refute_output --partial "stale task"
}

# Negative control for the read: the same message fresh lists its row.
@test "a fresh summary/bar is read from the broker agent-mqtt-publish uses" {
  feed hub/dotfiles:2=NEEDS:90:20
  barfeed 'NEEDS|dotfiles|fresh task|ask|20|hub/dotfiles:2'
  run "$MODULE"
  run tip
  assert_output --partial "fresh task"
  refute_output --partial "No session detail"
  assert_equal "$(cat "$MQTT_SUB_FIXTURE.args")" "-h mqtt.test -p 1883 -v -t agents/+/summary/bar -W 1"
}

# A former lease holder that is switched off keeps its retained copy, and the broker may send it first.
@test "of every retained copy the newest as_of wins, whichever arrives first" {
  feed hub/dotfiles:2=NEEDS:90:20
  barfeed 'NEEDS|dotfiles|fresh task|ask|20|hub/dotfiles:2'
  local fresh; fresh="$(cat "$MQTT_SUB_FIXTURE")"
  barfeed age=259200 'NEEDS|dotfiles|old holder task|ask|20|hub/dotfiles:2'
  printf '\nnot json\n%s\n' "$fresh" >> "$MQTT_SUB_FIXTURE"
  run "$MODULE"
  run tip
  assert_output --partial "fresh task"
  refute_output --partial "old holder task"
  refute_output --partial "No session detail"
}

@test "a broker it cannot reach is said as such, not as a missing topic" {
  feed hub/dotfiles:2=NEEDS:90:20
  barfeed -
  MQTT_SUB_RC=1 run "$MODULE"
  run tip
  assert_line --index 1 "<span color='$Y'>No session detail: cannot reach the broker mqtt.test:1883</span>"
  refute_output --partial "no summary/bar"
}

@test "a source summary/bar could not read is an amber line beside the rows it has" {
  feed hub/dotfiles:2=NEEDS:90:20
  barfeed 'err=agent-queue list: timed out' 'NEEDS|dotfiles|a task|ask|20|hub/dotfiles:2'
  run "$MODULE"
  run tip
  assert_line --index 1 "<span color='$Y'>Session detail incomplete: agent-queue list: timed out</span>"
  assert_output --partial "a task"
}

@test "a task with markup, a newline or a non-ASCII character stays one escaped ASCII row" {
  feed hub/a:1=NEEDS:30:12
  barfeed $'NEEDS|dotfiles|fix <b> & \xe2\x80\x94 line one\nline two|PR <#7>|12|hub/a:1'
  run "$MODULE"
  run tip
  assert_output --partial "fix &lt;b&gt; &amp; ? line one line two"
  assert_output --partial "PR &lt;#7&gt;"
}

@test "a long task or reason ends in ... so every line fits the bar channel's width" {
  feed hub/a:1=NEEDS:30:12
  barfeed "NEEDS|dotfiles|$(printf 't%.0s' $(seq 1 200))|$(printf 'r%.0s' $(seq 1 60))|12|hub/a:1"
  run "$MODULE"
  run plain
  assert_output --partial "ttt...  rrrrrrrrrrrrrrrrrrrrr...  12m"
  assert_equal "$(awk 'length > 120' <<< "$output")" ""
}

# comms-standard rule 12: the hover is checked against its channel. The negative control lints the same
# hover against a channel with fewer lines than it has, which must fail.
@test "the hover passes comms-lint --channel bar, and a channel with fewer lines fails it" {
  local args=() rows=() i
  for i in $(seq 1 60); do args+=("hub/w$i:1=WORKING:5"); rows+=("WORKING|dotfiles|task $i|busy|$i|hub/w$i:1"); done
  feed "${args[@]}"
  barfeed "${rows[@]}"
  run "$MODULE"
  plain > "$BATS_TEST_TMPDIR/hover.txt"
  run "$REPO_ROOT/.local/bin/comms-lint" --channel bar "$BATS_TEST_TMPDIR/hover.txt"
  assert_success
  { cat "$COMMS_CHANNELS"; printf '\n[channel.tight]\nmax_lines = 10\n'; } > "$BATS_TEST_TMPDIR/tight.toml"
  COMMS_CHANNELS="$BATS_TEST_TMPDIR/tight.toml" run "$REPO_ROOT/.local/bin/comms-lint" --channel tight "$BATS_TEST_TMPDIR/hover.txt"
  assert_failure
  assert_output --partial "too-many-lines"
}

@test "a stalled session turns the robot amber; the Stuck section, not a warning line, says which" {
  feed lab/uc-agent-1:1=WORKING:10 lab/uc-agent-9:1=STALLED:200:80
  barfeed 'STALLED|playground|chip art|PR #9 conflicts|80|lab/uc-agent-9:1'
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$Y" 2 "$Y:~1" "$Y:x1")"
  assert_equal "$(class)" warn
  run tip
  refute_output --partial "STALLED:"
  assert_line --index 1 "<b><span color='$Y'>Stuck</span></b>  1"
}

# Negative control: no published count is ? in amber, never a count made from anything else here.
@test "no published session counts read ? in amber and say so" {
  feed lab/uc-agent-1:1=WORKING:10 nofigs
  run "$MODULE"
  assert_equal "$(text)" "<span color='$Y'>$ICON</span> ?  <span color='$Y'>?</span>"
  assert_equal "$(class)" warn
  run tip
  assert_output --partial "no published session counts (summary/cards)"
}

@test "two live summary/cards topics that disagree read ? in amber, since Prometheus does not say which is newer" {
  feed lab/uc-agent-1:1=WORKING:10 conflict
  run "$MODULE"
  assert_equal "$(class)" warn
  assert_equal "$(jq -r .text <<< "$output" | grep -c '?')" 1
}

@test "a CHAT session is counted and leaves the robot green: the human's conversation is not attention" {
  feed hub/dotfiles:1=CHAT:10
  barfeed 'CHAT|dotfiles|chat||10|hub/dotfiles:1'
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$G" 1 "$D:c1")"
  assert_equal "$(class)" inactive
  run tip
  assert_line "also 1 chat"
}

@test "the only sessions textfile older than five minutes is red: the tick stopped" {
  feed hub/dotfiles:1=WORKING:10 mtime=900
  run "$MODULE"
  assert_equal "$(class)" critical
  run tip
  assert_output --partial "fleet_sessions.prom on h1 is 15m old"
}

# With every file stale the join leaves no session series, only the bucket order and the file's age.
@test "every textfile stale is red, and the published counts are not blamed" {
  feed mtime=900
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$R" 0)"
  assert_equal "$(class)" critical
  run tip
  assert_output --partial "fleet_sessions.prom on h1 is 15m old"
  refute_output --partial "no published session counts"
}

# The leftover from a host that once held the lease: no host label, two days old, beside a fresh file.
@test "a stale textfile beside a fresh one is named once by its instance in amber, and the robot is not red" {
  feed hub/dotfiles:1=WORKING:10 stale=183000
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$Y" 1 "$Y:~1")"
  assert_equal "$(class)" warn
  run tip
  assert_equal "$(grep -c 'fleet_sessions.prom on' <<< "$output")" 1
  assert_line --index 1 --partial "<span color='$Y'>fleet_sessions.prom on 10.0.0.9:9100 is 2d2h old"
  refute_output --partial "color='$R'>fleet"
}

# Negative control: the same fleet with only fresh files has no such line and a green robot.
@test "a fresh textfile alone has no stale line and a green robot" {
  feed hub/dotfiles:1=WORKING:10
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$G" 1 "$Y:~1")"
  run tip
  refute_output --partial "fleet_sessions.prom on"
}

# Prometheus answers the stub's JSON whatever is asked, so what is asked is pinned on the query.
@test "the query reads the sessions figures of a live summary/cards topic and the textfile's age, and nothing per session" {
  feed hub/dotfiles:1=WORKING:10:3
  run "$MODULE"
  local q
  q="$(sed -n 's/.* --data-urlencode query=//p' "$FX/curl.args")"
  [[ "$q" == 'node_textfile_mtime_seconds{file=~".*/fleet_sessions.prom"} or ({__name__=~"mqtt_figures_sessions_(headline|working|need_you|stalled|ready_to_close|chat|other)", topic=~"agents_.+_summary_cards"} and on (topic) cc:agents_topic_live)' ]]
  [[ "$q" != *agent_session_* ]]
}

@test "the total is the whole fleet: chat, stalled and parked sessions, a worker's too, are in it" {
  feed hub/dotfiles:1=WORKING:10 lab/uc-agent-1:1=NEEDS:20 lab/uc-agent-2:1=DONE:30 \
    lab/uc-agent-3:1=STALLED:200:80 razer@lab/dotfiles-agent-4:1=CHAT:300 \
    razer@lab/dotfiles-agent-5:1=CHAT:300 lab/uc-agent-6:1=PARKED:50
  barfeed -
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$Y" 7 "$Y:~1" "$Y:!1" "$Y:x1" "$G:${CK}1" "$D:c2" "$D:+1")"
  run tip
  assert_line --index 0 --partial "7 = "
}

@test "no sessions with a fresh textfile is inactive zeros" {
  feed
  run "$MODULE"
  assert_equal "$(text)" "$(bar "$G" 0)"
  assert_equal "$(class)" inactive
}

# Negative control: no textfile on Prometheus is a missing feed, never a quiet 0.
@test "no fleet_sessions.prom on Prometheus reads amber and says so" {
  feed mtime=-
  run "$MODULE"
  assert_equal "$(class)" warn
  run tip
  assert_output --partial "no fleet_sessions.prom on Prometheus"
}

@test "Prometheus unreadable reads ? in amber, never blank" {
  feed
  CURL_FAIL=1 run "$MODULE"
  assert_success
  assert_equal "$(text)" "$ICON <span color='$Y'>?</span>"
  assert_equal "$(class)" warn
}
