# shellcheck shell=bash
# The fixtures and setup every tests/unit/fleet_dispatch/*.bats file loads. Everything that could
# launch, claim or judge is a stub; calls.log records what it would do.

# fleet-dispatch: which rows may start an unattended session, and the bookkeeping around it.
# Everything that could launch, claim or judge is a stub; calls.log records what it would do.

# acct <name:reasons[:dir[:why]]>... -> claude-acct room --json answers these accounts, best rank
# first (main's dir is empty), with claude-acct's pick (the first with room) and its refusal
# sentence when there is none. reasons is ok, or every refusal joined by commas (pace, reserve,
# five_hour, capped, unread); why is the first refusal's words, a stock sentence when not
# given. Each ask is counted in room.n, and acct.<n>.json, when present, answers ask n (from 0).
# Its `sources` are the rows srcs wrote, none by default. Every other verb exits 0. The same accounts,
# `<name> <dir>` a line, are the accounts file (CLAUDE_ACCT_CONFIG) the account= a start records is read from.
acct() {
  local text; local -a out
  # The answer on the first line, then the accounts file's lines.
  # bounded: a test fixture value
  text=$(jq -rn '
    {pace: "1 point over its weekly pace", reserve: "90% of its week used, inside the last 15% kept for the human",
     five_hour: "its 5h window at 90%",
     capped: "out of its week", unread: "its usage cannot be read"} as $stock
    | [$ARGS.positional | to_entries[] | (.value | split(":")) as $f | ($f[3:] | join(":")) as $w
       | (($f[1] // "") | split(",") | map(select(. != "ok"))) as $no
       | {name: $f[0], dir: ($f[2] // ""), state: (if $no == ["unread"] then "unread" else "ok" end), rank: (.key + 1),
          room: {ok: ($no == []), reason: ($no[0] // "ok"), reasons: $no, capped: ($no | index("capped") != null),
                 why: (if $no == [] then "it has room" elif $w != "" then $w else $stock[$no[0]] end)}}]
    | ([.[] | select(.room.ok)] | first | .name) as $p
    | ([.[] | select(.state != "unread")] | first) as $c
    | ({pick: $p, accounts: .,
        why: (if $p then null elif any(.[]; .state == "unread") then "no account has room and one cannot be read"
              elif $c == null then "no account has room under its weekly pace"
              else "no account has room; \($c.name) is the closest, \($c.room.why)" end)} | tojson),
      (.[] | "\(.name) \(if .dir == "" then "-" else .dir end)")' --args "$@") || return
  mapfile -t out <<<"$text"
  printf '%s\n' "${out[0]}" > "$NOTES_FIXTURE/acct.json"
  { [ "${#out[@]}" -lt 2 ] || printf '%s\n' "${out[@]:1}"; } > "$CLAUDE_ACCT_CONFIG"
  rm -f "$NOTES_FIXTURE/room.n"
  stub claude-acct '[ "$1" != scope ] || { shift; exec "$@"; }   # a headless pane line run by a test: no user manager here
if [ "$1 ${2:-}" = "room --source" ]; then
  echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"
  # --json: the row, its why the src.<name> text past "<name>: ", and live.<name> (a JSON object) merged in.
  if [ "${4:-}" = --json ]; then
    w=$(cat "$NOTES_FIXTURE/src.$3" 2>/dev/null) && ok=false || ok=true
    # bounded: a test fixture value
    jq -nc --arg n "$3" --arg w "${w#"$3: "}" --argjson ok "$ok" --argjson x "$(cat "$NOTES_FIXTURE/live.$3" 2>/dev/null || echo {})" \
      '"'"'{name: $n, live: 0, max_live: 2, room: {ok: $ok, why: (if $ok then "it has room" else $w end)}} + $x'"'"'
    [ "$ok" = true ]; exit
  fi
  [ -e "$NOTES_FIXTURE/src.$3" ] && { cat "$NOTES_FIXTURE/src.$3"; exit 1; }
  # --model <route>: route_spent refused that route alone, whatever the source row says.
  if [ "${4:-}" = --model ]; then r=$(printf %s "${5:-}" | tr -c "A-Za-z0-9._-" _)
    [ -e "$NOTES_FIXTURE/route.$r" ] && { cat "$NOTES_FIXTURE/route.$r"; exit 1; }; fi
  echo "$3: room"; exit 0
fi
[ "$1 ${2:-}" = "room --json" ] || exit 0
n=$(cat "$NOTES_FIXTURE/room.n" 2>/dev/null || echo 0); echo $((n + 1)) > "$NOTES_FIXTURE/room.n"
f="$NOTES_FIXTURE/acct.json"; [ ! -e "$NOTES_FIXTURE/acct.$n.json" ] || f="$NOTES_FIXTURE/acct.$n.json"
jq -c --slurpfile s <(cat "$NOTES_FIXTURE/sources.json" 2>/dev/null || echo "[]") ".sources = \$s[0]" "$f"
# room.rc: the exit the real one gives with its answer whole (1: no account to pick).
[ ! -e "$NOTES_FIXTURE/room.rc" ] || exit "$(cat "$NOTES_FIXTURE/room.rc")"'
}

# srcs <name:reasons:rank>... -> the sources claude-acct room --json lists beside the accounts:
# reasons is ok or a refusal (reserve, max_live, parent), rank the source's (lower is used first). A
# refused one also refuses `room --source`, so a launch past routing reads the same verdict.
srcs() {
  local spec name reasons rank rows='[]'
  for spec in "$@"; do
    IFS=: read -r name reasons rank <<<"$spec"
    # bounded: a test fixture value
    rows=$(jq -c --arg n "$name" --arg r "$reasons" --argjson k "$rank" '. + [{name: $n, kind: "x", state: "ok", rank: $k, live: 0,
      room: {ok: ($r == "ok"), reason: $r, reasons: (if $r == "ok" then [] else [$r] end),
             why: (if $r == "ok" then "it has room" else "inside its \($r)" end)}}]' <<<"$rows")
    rm -f "$NOTES_FIXTURE/src.$name"
    [ "$reasons" = ok ] || echo "$name: inside its $reasons" > "$NOTES_FIXTURE/src.$name"
  done
  printf '%s\n' "$rows" > "$NOTES_FIXTURE/sources.json"
}

# A harness's `ready` as the real map states it (`agent-ask launch-ready`): a Claude TUI pane waits on the text its mode shows,
# a headless run takes its brief as an argument. JSON, for jq --argjson or spliced into a jq program.
READY_TUI='{"signal": "pane-text", "text": {"bypassPermissions": "bypass permissions on", "plan": "plan mode on"}}'
READY_NONE='{"signal": "none", "why": "its brief is an argument of its command"}'

# The tests dir, from this file's own place: queue_job_item.bats in tests/unit loads these fixtures too, so a path
# relative to BATS_TEST_DIRNAME would differ per loader.
FD_TESTS_DIR="$(cd "${BASH_SOURCE[0]%/*}/../.." && pwd)"

setup() {
  # By this file's own path: a test one level up (queue_job_item.bats) loads it too.
  local tests_dir
  tests_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  load "$tests_dir/vendor/bats-support/load"
  load "$tests_dir/vendor/bats-assert/load"
  load "$tests_dir/helpers/sandbox"
  load "$tests_dir/helpers/gh_annotations"
  sandbox_init basic
  ANN_DIR=$NOTES_FIXTURE
  stubs_open   # to stubs_close below: nothing in between runs a stub
  agent_conf_seed
  echo false > "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.queue"   # no PR is in a merge queue unless a test says so (stubs/gh)
  # This machine is state, as in sandbox_fleet and fleet_sessions/common.bash, never the host it runs on: unpinned, fleet-hosts.sh sets FLEET_HOST to the hostname, so on razer-laptop the fixture's worker of that name read as this machine and `hosts` listed none (ar-10174). A test that plays the worker exports FLEET_HOST=razer-laptop itself.
  export FLEET_HOST=state
  # The user journal reap's oom_killed reads, a worker's or this machine's, is ssh.journal, one "<unit>: <message>" line each as -o cat prints them, and journalctl
  # prints the lines whose unit matches its -u glob: none without the file, never this machine's own journal.
  # Its kernel log (_TRANSPORT=kernel) is kernel.journal, one "oom-kill:" record a line.
  stub journalctl 'echo "journalctl $*" >> "$NOTES_FIXTURE/calls.log"; u=
case " $* " in *" _TRANSPORT=kernel "*) cat "$NOTES_FIXTURE/kernel.journal" 2>/dev/null; exit 0 ;; esac
while [ $# -gt 0 ]; do [ "$1" != -u ] || u=$2; shift; done
[ -n "$u" ] && [ -e "$NOTES_FIXTURE/ssh.journal" ] || exit 0
while IFS= read -r l; do [[ ${l%%: *} != ${u//\\/\\\\} ]] || printf "%s\n" "$l"; done < "$NOTES_FIXTURE/ssh.journal"'
  export FLEET_DISPATCH_DIR="$HOME/.agent/dispatch"
  export PLAN_CUTOVER_EPOCH=0   # every approval is after the cutover unless a test is about it, so no test reads the wall clock against the shipped moment (merry-wondering-gizmo P9)
  sandbox_worlds
  export DISPATCH_PROFILES=bnb
  # The tuning these cases are written against: the code defaults of the keys the agentctl conf sets
  # hold every start ("a key the conf sets gets a neutral default"), and the sandbox has no conf.
  export DISPATCH_MAX_LOAD=0.7
  export DISPATCH_PROJECT_MAP="$SANDBOX/map.json"
  export DISPATCH_POLICY="$SANDBOX/policy.md"
  export DISPATCH_WORKERS="$SANDBOX/workers.json"
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  export DISPATCH_GATES="$REPO_ROOT/.config/fleet-dispatch/gates.tsv"
  # The tier-3 regexes the repo ships, held in the environment so a case that points DISPATCH_CLASSES at its own file keeps them.
  local t3
  t3=$(jq -r '.tier3 | "DISPATCH_T3_SKIP=\(.skip | @sh) DISPATCH_T3_OBSERVER=\(.observer | @sh)
    DISPATCH_CLEANUP_NOT=\(.cleanup_not | @sh)"' "$REPO_ROOT/.config/fleet-dispatch/classes.json") || return
  eval "$t3"
  export DISPATCH_T3_SKIP DISPATCH_T3_OBSERVER DISPATCH_CLEANUP_NOT
  echo '{"board": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  export DISPATCH_LOADAVG="$SANDBOX/loadavg"
  # This machine's memory as `fleet-dispatch mem` reads it: 64 GiB, 60 available, no cgroups (no k3s pods, no slice cap, no sessions).
  export DISPATCH_MEMINFO="$SANDBOX/meminfo" DISPATCH_CGROUP="$SANDBOX/cgroup"
  printf 'MemTotal: 67108864 kB\nMemAvailable: 62914560 kB\n' > "$DISPATCH_MEMINFO"
  export DISPATCH_JUDGE_CMD=judge-stub   # on PATH: the command is a word list, and the sandbox path has a space
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  # No CPU sample unless a test is about it (the `cpu_busy` field), so the pace reads load average alone, as the
  # runner's own /proc/stat would otherwise decide the load cases.
  export DISPATCH_CPU_SAMPLES="$SANDBOX/cpu.samples" DISPATCH_PROC_STAT="$SANDBOX/stat"
  echo 'cpu  0 0 0 0 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  # No live run unless a test is about it (codex_run): process_run_live reads this empty /proc, so a sibling test's
  # agent-codex stub on the CI runner is not a live run here (run 49658115630 read one as cx's and failed a start).
  export DISPATCH_PROC="$SANDBOX/proc"
  export DISPATCH_GRANT_CACHE="$SANDBOX/bot-grants"
  export DISPATCH_FEED_TTL=0 DISPATCH_FEED_CACHE="$SANDBOX/promote-feed.json"   # promote reads the board every time unless a test is about promote_feed
  export DISPATCH_KEPT_MIN=0   # headroom and hosts read now unless a test is about kept_read, as a test changes the fixtures after a pass
  # The machine the load pace judges, whatever the runner's cores: 28 under the fixture's 0.7 pace. A new start holds a core
  # until the load shows it, so a small runner would hold a test's third start.
  stub nproc 'echo 40'
  printf '%s\n' 'policy' '- (fits) dispatch' '- (unclear) not clear' > "$DISPATCH_POLICY"
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/app" "$SANDBOX/sheets"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub_notes
  stub_notes_log
  stub_notes_retire
  # logline's journal (`logger -t fleet-dispatch`): each line to $FLEET_DISPATCH_JOURNAL.
  export FLEET_DISPATCH_JOURNAL="$SANDBOX/journal"
  stub logger 'printf "%s\n" "${@: -1}" >> "$FLEET_DISPATCH_JOURNAL"'
  stub agent-hold 'exit 0'
  stub store-sync 'exit 0'   # reap reads a peer host's items from origin (stores_fresh); this one is current
  stub store-sync-age 'exit 0'
  # headless_land's transient unit (dispatch_land): land-unit.rc, when present, is its start's exit; with none the
  # start fails, so a green PR goes to its lander unless a test is about the headless land, and no test starts a real
  # unit or agent-land. Any other systemd-run (sys.rs no_inherit's scope) runs its command.
  stub systemd-run "$LAND_UNIT_STUB"'
while [ "${1#-}" != "$1" ]; do [ "$1" != -- ] || { shift; break; }; shift; done
exec "$@"'
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  stub fleet-presence 'echo "away 45 tmux"'
  # A fresh fleet state document with no session in it, unless a test adds them.
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  fleet_state 0
  stub fleet-bench 'exit 0'
  # What the k3s nodes' pods book (hub booked): $NOTES_FIXTURE/hub.booked, else nothing booked; hub.rc,
  # when present, is a cluster that did not answer.
  stub hub '[ "$*" = "booked --json" ] || exit 2
[ ! -e "$NOTES_FIXTURE/hub.rc" ] || { echo "hub booked: http://prom.test did not answer (curl exit status: 7)" >&2; exit "$(cat "$NOTES_FIXTURE/hub.rc")"; }
cat "$NOTES_FIXTURE/hub.booked" 2>/dev/null || echo "{}"'
  stub fleet-triage 'exit 0'
  stub fleet-shepherd 'exit 1'
  export CLAUDE_ACCT_CONFIG="$SANDBOX/accounts"
  acct main:ok   # main account with room; a test that wants the alt one restubs it
  stub model-lane 'echo "{\"dispatch_model\":\"opus\"}"'
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  stub judge-stub 'echo "judge called" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/judge.out" 2>/dev/null'
  # The real agent-queue front, a launcher of a hard link (sandbox_split_tool): a test that restubs it rewrites the launcher.
  sandbox_split_tool agent-queue
  export WORKFLOW_SCOPE_FILE="$SANDBOX/gh-workflow-scope"; echo "$EPOCHSECONDS no" > "$WORKFLOW_SCOPE_FILE"   # kit never reads the real gh token (workflow_scope_held)
  # The ladder `notes projects --stages` prints; the stub answers projects lists only.
  export LAB_STAGES="draft dev alpha beta prod"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_PROJECT_MAP="$DISPATCH_PROJECT_MAP" AGENT_QUEUE_START=0
  # Fixtures seed the queue as dispatch's pull would; a test of the board-only rule unsets it.
  export AGENT_CALLER_FAKE='{"kind":"dispatch"}'
  # The launch env as stow deploys it, off the LAN (getent fails), so a start reads its defaults
  # (dropped_tools) and adds no telemetry unless a test stubs getent to say it is on the LAN.
  mkdir -p "$HOME/.config/shared-hooks"
  ln -s "$REPO_ROOT/.config/shared-hooks/claude-telemetry.sh" "$HOME/.config/shared-hooks/"   # a link, so it finds the agent-core beside it
  # The map a start reads when no test points DISPATCH_HARNESSES elsewhere: claude's ready, as the real map states it.
  mkdir -p "$HOME/.config/agentctl"
  jq -n "{harnesses: {claude: {ready: $READY_TUI}}}" > "$HOME/.config/agentctl/harnesses.json"
  stub getent 'exit 2'
  stubs_close
  unset CLAUDE_AUTO_DROP_TOOLS
  # The prefix every launch line starts with (agent-core telemetry launch-env, tested in claude_telemetry.bats).
  LAUNCH_ENV=$("$REPO_ROOT/.local/bin/agent-core" telemetry launch-env "$PWD" 2>/dev/null)
  # What a start of the fleet carries: the same, then the fixture conf's model pin.
  PINNED_ENV="${LAUNCH_ENV}ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5 ANTHROPIC_DEFAULT_SONNET_MODEL=claude-sonnet-5-5 "
  source_untraced "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch"
  # capabilities.md's reader (capability_keys), which the entry no longer sources
  source_untraced "$REPO_ROOT/.local/lib/capabilities.sh"
  # A sandboxed launch line runs claude under the built agent-core, named by its real path.
  AGENT_CORE=$(readlink -f "$REPO_ROOT/.local/bin/agent-core")
}

# The verbs and reads that are native (fleet src/dispatch: stats.rs, covered.rs, locks.rs, routerows.rs, judging.rs), by the name a case calls: each
# runs the binary, so a stub it should meet is one on PATH and a setting it should read is exported.
dispatch_stats() { "$REPO_ROOT/.local/bin/fleet-dispatch" stats "$@"; }
cmd_promote() { "$REPO_ROOT/.local/bin/fleet-dispatch" promote "$@"; }
cmd_covered() { "$REPO_ROOT/.local/bin/fleet-dispatch" covered; }
cmd_route() { "$REPO_ROOT/.local/bin/fleet-dispatch" route "$@"; }
# latest_verdicts -> the verdict in force on each row, a JSON line each (records.rs, the `verdicts` read).
latest_verdicts() { "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts; }
# policy_sig -> the sig a verdict made now carries; judge <rows> -- the judge's calls for those rows (judging.rs).
policy_sig() { dispatch_store policy-sig; }
judge() { (walk_env; dispatch_store judge ${JUDGE_NOWAIT:+--nowait 1} <<<"$1"); }
lock_holders() { dispatch_store runnable --want holders --active <(dispatch_store active-items --scratch "${SCRATCH:-}") </dev/null; }
# item_brief <item json> [harness] -> the start's whole brief for the item, by the store's item-brief op (brief.rs, the builder startrun.rs St::brief calls).
item_brief() { route_store item-brief --harness "${2:-claude}" --tries "$DISPATCH_FIX_TRIES" --codex-sessions "$CODEX_SESSIONS" <<<"$1"; }

# class_floors <requested min_live> <cleanup min_live> [game min_live] -> a classes.json mix with those
# minimums: the queue's mix ranks by them, and project_gaps (floor_shortfall) reads the third, a `game`
# project class. A case that never calls it has no mix.
class_floors() {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  # bounded: a test fixture value
  jq -n --argjson r "$1" --argjson c "$2" --argjson g "${3:-null}" '{on: true, window_days: 7, classes: [
    {name: "requested", share: 60, tags: ["requested"], min_live: $r},
    {name: "cleanup", share: 10, tags: ["cleanup"], min_live: $c},
    (if $g == null then empty else {name: "game", share: 10, projects: ["game"], min_live: $g} end),
    {name: "rest", share: 30, default: true}]}' > "$AGENT_QUEUE_CLASSES"
}

source "${BASH_SOURCE[0]%/*}/reap_steps.bash"   # the reap's steps one at a time, by their store ops

# store_fails <op> <command>... -- the command with that one store op failing, every other op real. Call it under
# `run`, whose subshell ends the fake.
store_fails() {
  FAIL_OP=$1; shift
  eval "real_$(declare -f dispatch_store)"
  dispatch_store() { [ "$1" != "$FAIL_OP" ] || return "${FAIL_RC:-1}"; real_dispatch_store "$@"; }
  "$@"
}

# The first line of every systemd-run stub: a `--unit fleet-land-*` start (headless_land) logs and exits land-unit.rc, else 1.
LAND_UNIT_STUB='case " $* " in *" --unit fleet-land-"*) echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; exit "$(cat "$NOTES_FIXTURE/land-unit.rc" 2>/dev/null || echo 1)" ;; esac
'
# fleet-dispatch runs agent-queue's and claude-acct's verbs in its own process, past PATH: FLEET_TOOL_STUBS (kept.rs) sends those calls to
# the stub too. Its dir holds only the tools a test stubs, never $SANDBOX/bin's link to the real queue, so an unstubbed one is the in-process call.
# Its asks post through $AGENT_ASK (ask/forqueue.rs), so a stubbed agent-ask is that program too.
stub() {
  # The plan ops (`agent-queue store ...`) are the real binary's own file reads, never a queue verb a test fakes: a stubbed agent-queue passes them through.
  if [ "$1" = agent-queue ]; then stub_bin "$1" "[ \"\$1\" != store ] || exec '$REPO_ROOT/.local/bin/agent-queue' \"\$@\"
$2"; else stub_bin "$1" "$2"; fi
  case "$1" in agent-queue | claude-acct)
    export FLEET_TOOL_STUBS="$SANDBOX/tool-stubs"; mkdir -p "$FLEET_TOOL_STUBS"
    printf '#!/usr/bin/env bash\nexec %q "$@"\n' "$SANDBOX/bin/$1" > "$FLEET_TOOL_STUBS/$1"; stub_mode "$FLEET_TOOL_STUBS/$1" ;;
  agent-ask) export AGENT_ASK="$SANDBOX/bin/agent-ask" ;;
  esac
}
# stub_pr_files '<body>' -- forge-pr's `files [--lines] <owner/repo> <N>` runs <body> ($1 the repo, $2 the number); every other verb is
# the repo's own. A path <body> prints with no `<count> TAB` before it reads as no count, so it locks (locks.rs `locked`).
stub_pr_files() { stub forge-pr "[ \"\$1\" = files ] || exec '$REPO_ROOT/.local/bin/forge-pr' \"\$@\"; shift; [ \"\$1\" != --lines ] || shift
$1"; }
# mask_sid <log>... -> each launch's random `--session-id <uuid>` becomes `--session-id SID` (and its
# AGENT_QUEUE_SID=<uuid> export AGENT_QUEUE_SID=SID), so a test can assert the whole command line.
mask_sid() { sed -i -E 's/--session-id [0-9a-f-]{36}/--session-id SID/g; s/AGENT_QUEUE_SID=[0-9a-f-]{36}/AGENT_QUEUE_SID=SID/g' "$@"; }

# kernel_oom <task> <item unit> -- the kernel log's record of its kill of <task> in that item's agent scope.
kernel_oom() {
  local scope="agent-game-$2-4242.scope"
  printf 'oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=%s,mems_allowed=0,oom_memcg=/user.slice,task_memcg=/user.slice/user-1000.slice/user@1000.service/app.slice/%s,task=%s,pid=7,uid=1000\n' \
    "$scope" "$scope" "$1" >> "$NOTES_FIXTURE/kernel.journal"
}

# started_item <slug> <session> [origin] [area] [from] [state] [project] -- a started queue item on
# that session (<server>:<name>): the one record of a running session.
started_item() {
  local d="$AGENT_QUEUE_DIR/${6:-running}"; mkdir -p "$d"
  {
    printf 'slug: %s\nproject: %s\nmode: oneshot\npriority: high\nfrom: %s\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n' "$1" "${7:-game}" "${5:-human}"
    printf 'started: 2026-11-03T10:00:00Z\nsession: %s\n' "$2"
    [ -z "${3:-}" ] || printf 'origin: %s\n' "$3"
    [ -z "${4:-}" ] || printf 'area: %s\n' "$4"
    [[ "${5:-}" != board:* ]] || printf 'owner: human\nprofile: bnb\n'
    printf -- '---\n%s\n' "$1"
  } > "$d/20261103-100000-$1.md"
}

# A notes stand-in with state: rows.<project>.<lane> holds "key<TAB>raw line". `start` sets one
# row to [/] and `unstart` back to [ ], as the real CLI does, and a row already there is left
# unchanged: the row whose line is the query under --exact, else the one with that id, else the
# first whose key contains it. A row going to [/] with no id gets the next gm-N and the id goes
# out on its own line, unless the fixture says the project has no code (nocode.<project>).
# `board --json` lists each row with its #tags, an [x] one under `done` as the real board does, `open_of` its open rows by #of/ parent (none with $F/board.no_open_of, as an old notes), and
# `--id` those rows by id ($F/board.id.fail fails that read with its text);
# `tag (--add|--remove <tag>)... <id>` edits the row's tags, and the feed reads an #owner/<human|agent> tag as `owner` (null with none); `log` prints log.jsonl, or fails once log.fail exists, and `ingest record` appends to it.
# `ptask <project> inbox --json` lists $F/inbox.<project>, and `board --json` counts each such file under `projects`.
# `outbox list` prints $F/outbox, the waiting lines as `line<TAB>text`.
stub_notes() {
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
F="$NOTES_FIXTURE"; printf 'notes %s\n' "$*" >> "$F/calls.log"
args=(); lane=human; exact=0
while [ $# -gt 0 ]; do
  case "$1" in --profile) shift 2 ;; --owner) lane=$2; shift 2 ;; --exact) exact=1; shift ;; --) shift ;; *) args+=("$1"); shift ;; esac
done
case "${args[0]}" in
  log|ingest) exec "${0%/*}/notes-log" "${args[@]}" ;;   # stub_notes_log
  outbox) cat "$F/outbox" 2>/dev/null || true ;;   # an empty outbox lists nothing and succeeds, as notes does
  projects)   # $F/projects.fail fails the plain list (the project read), as a lock or timeout would
    [[ " ${args[*]} " == *" --"* ]] || [ ! -f "$F/projects.fail" ] || exit 1
    case " ${args[*]} " in
      *" --prios "*) cat "$F/prios" 2>/dev/null ;;
      *" --stats "*) [ -f "$F/stats.json" ] && cat "$F/stats.json" || echo '[]' ;;
      # `--front-page <dir>`: the sheet cases of projects/versions.rs::sheet_path, else summary.md, as the shared stub answers
      *" --front-page "*) d="${args[2]%/}"   # $F/front-page.fail fails it, as a lock or timeout would
        if [ -f "$F/front-page.fail" ]; then exit 1
        elif grep -q '^Version:' "$d/README.md" 2>/dev/null; then echo "$d/README.md"
        elif [ -f "$d/tasks.md" ]; then echo "$d/tasks.md"
        else echo "$d/summary.md"; fi ;;
      *) cat "$F/projects" 2>/dev/null ;;
    esac ;;
  row)   # `row id`: the id of a line ending in an `<!-- id:<id> -->` marker, as the shared stub reads it; this stub's
    # adds print none, so a filed row has no id and is not linked. Read as `row parse`, every add linked one made-up
    # row, and two items on it are refused (story_owner, ar-8037).
    [ "${args[1]:-}" != id ] || { sed -nE 's/.*<!--(.* )?id:([a-z0-9]+-[0-9]+)( [^>]*)?-->[[:space:]]*$/\2/p'; exit 0; }
    # `row parse`: a stand-in for the grammar's home (notes-cli), enough for these fixtures: type(area): with a type in kinds.json.
    # A last line with no newline is a line too, as notes-cli reads it (add-run sends one bare).
    while IFS= read -r l || [ -n "$l" ]; do
      t=$(sed -nE 's/^(- \[.\] )?([a-z]+)\([a-z0-9-]+\):.*/\2/p' <<<"$l"); a=$(sed -nE 's/^(- \[.\] )?[a-z]+\(([a-z0-9-]+)\):.*/\2/p' <<<"$l")
      if [ -n "$t" ] && jq -e --arg t "$t" 'has($t)' "$DISPATCH_KINDS" >/dev/null 2>&1; then printf '%s\t%s\t%s\t1\n' "$t" "$a" "$(sed -E 's/^(- \[.\] )?[a-z]+\([a-z0-9-]+\): *//' <<<"$l")"
      else printf -- '-\t-\t%s\t0\n' "$l"; fi
    done ;;
  board)
    [[ " ${args[*]} " != *" --id "* ]] || [ ! -f "$F/board.id.fail" ] || { cat "$F/board.id.fail" >&2; exit 1; }
    # A fixture with board.sprints (one JSON array of the feed's `sprints`) adds them to the feed; without one it is [], as the real feed always carries it.
    # open_of counts open rows by their of/ parent before the later.version cut, as notes reads every release for it.
    of='open_of: ([.[] | select(.state != "done") | .tags[]? | select(startswith("of/")) | .[3:]] | group_by(.) | map({key: .[0], value: length}) | from_entries)'
    { if [ -f "$F/board.rows" ]; then jq -sc "{rows: ., done: [], $of}" "$F/board.rows"
    else
      for f in "$F"/rows.*.*; do
        [ -f "$f" ] || continue
        p=${f#"$F/rows."}; lane=${p##*.}; p=${p%.*}
        # profile.<project> names the project's profile (bnb when there is none)
        jq -Rn --arg p "$p" --arg l "$lane" --arg pf "$(cat "$F/profile.$p" 2>/dev/null || echo bnb)" '
          inputs | split("\t") | {profile: $pf, project: $p, id: ((.[1] | capture("<!-- id:(?<i>[^ ]+)") | .i) // .[0]), raw: .[1],
            # As notes gives them: tags lower-cased for grouping, tags_cased as written (a gate value is data).
            tags_cased: [.[1] | split("<!--")[0] | scan("(?:^|\\s)#([A-Za-z0-9_./-]+)") | .[0]],
            tags: [.[1] | split("<!--")[0] | scan("(?:^|\\s)#([A-Za-z0-9_./-]+)") | .[0] | ascii_downcase],
            since: ((.[1] | capture("since:(?<d>[0-9]{4}-[0-9]{2}-[0-9]{2})") | .d) // null),
            marker: ((.[1] | capture("<!-- (?<m>.*) -->") | .m) // ""), owner: ((.[1] | split("<!--")[0] | capture("(?:^|\\s)#owner/(?<o>human|agent)(?:\\s|$)"; "i") | .o | ascii_downcase) // $l),
            # the row a dup close folded it into, as notes reads `dup:<id>` from the marker
            dup: ((.[1] | capture("<!--.* dup:(?<d>[^ ]+)") | .d) // null),
            state: (if (.[1] | startswith("- [/]")) then "doing" elif (.[1] | startswith("- [x]")) then "done" else "open" end)}' < "$f"
      done | jq -sc "{rows: map(select(.state != \"done\")), done: map(select(.state == \"done\")), $of}" |
        # $F/later.version names a release past the open one (v2.0.0): its open rows answer only --id, as the real feed lists the open release alone
        if [[ " ${args[*]} " == *" --id "* ]] || [ ! -f "$F/later.version" ]; then cat
        else jq -c --arg later "$(cat "$F/later.version")" '.rows |= map(select(.tags | index($later) | not))'; fi
    fi; } | if [ -f "$F/board.no_open_of" ]; then jq -c 'del(.open_of)'; else cat; fi | if [ -f "$F/board.sprints" ]; then jq -c --slurpfile s "$F/board.sprints" '. + {sprints: $s[0]}'; else jq -c '. + {sprints: (.sprints // [])}'; fi |
    # `projects`: each project with an $F/inbox.<project> file, its profile ($F/profile.<project>, else none) and its Inbox count
    # bounded: a test fixture value
    jq -c --argjson pj "$(for i in "$F"/inbox.*; do [ -f "$i" ] || continue; q=${i#"$F/inbox."}
        # bounded: a test fixture value
        jq -n --arg p "$q" --arg pf "$(cat "$F/profile.$q" 2>/dev/null)" --argjson n "$(grep -c . "$i")" '{project: $p, profile: $pf, inbox: $n}'
      done | jq -sc .)" '. + {projects: $pj}' |
    # --id <ID>...: `{today, rows}` of every row, open or closed, with one of those ids, as the real lookup.
    if [[ " ${args[*]} " == *" --id "* ]]; then
      ids=(); for ((i = 1; i < ${#args[@]}; i++)); do [ "${args[i]}" != --id ] || ids+=("${args[i+1]}"); done
      jq -c --args '$ARGS.positional as $ids | {today: "", rows: [(.rows + .done)[] | select(.id as $i | $ids | index($i))]}' "${ids[@]}"
    # $F/waiting: the ids that sit in `## Waiting`, one a line, which only --waiting lists, under their own key
    elif [ -f "$F/waiting" ]; then
      w=; [[ " ${args[*]} " != *" --waiting "* ]] || w=1
      jq -c --rawfile ids "$F/waiting" --arg w "$w" '($ids | split("\n")) as $in
        | ([.rows[] | select(.id | IN($in[]))]) as $held | .rows |= map(select(.id | IN($in[]) | not))
        | if $w != "" then .waiting = $held else . end'
    else cat; fi ;;
  ptask)
    p="${args[1]}"; f="$F/rows.$p.$lane"
    # a sheet that refuses the row: touch $F/refuse.<project> (or $F/refuse.<project>.<lane>, one side only), or write
    # notes' exit code in it (6: the gate or the daily cap) and, on its second line, the reason notes says on stderr
    r="$F/refuse.$p"; [ -f "$r" ] || r="$F/refuse.$p.$lane"
    [ "${args[2]}" != add ] || [ ! -f "$r" ] || { sed -n 2p "$r" >&2; exit "$(grep -m1 . "$r" || echo 1)"; }
    # `inbox --json`: $F/inbox.<project>, one line each (unfile appends there), as notes lists the `## Inbox`
    [ "${args[2]}" != inbox ] || { jq -Rnc '[inputs | select(length > 0) | sub("^- (\\[.\\] )?"; "") | {text: ., raw: ., details: []}]' "$F/inbox.$p" 2>/dev/null || echo '[]'; exit 0; }
    [ -f "$f" ] || [ "${args[2]}" = owner ] || exit 0
    case "${args[2]}" in
      # $F/later.version (v2.0.0) aims a row tagged with it past the open release: `list` leaves it out, as notes does,
      # and --all lists it, each row with notes' fifth column, its version (v1.0.0 the open one)
      list) all=0; [[ " ${args[*]} " != *" --all "* ]] || all=1
        awk -F'\t' -v f="$f" -v all="$all" -v later="$(cat "$F/later.version" 2>/dev/null)" '$2 ~ /^- \[[ \/]\]/ {
          v = (later != "" && index($2, "#" later)) ? later : "v1.0.0"
          if (v != "v1.0.0" && !all) next
          print f "\t" NR "\t" $1 "\t" $2 (all ? "\t" v : "") }' "$f" ;;
      start|unstart)
        n=$(cat "$F"/rows.*.* | grep -c 'id:gm-'); [ ! -f "$F/nocode.$p" ] || n=''
        Q="${args[3]}" awk -F'\t' -v OFS='\t' -v exact="$exact" -v n="$n" -v out="$f.out" -v verb="${args[2]}" '
          BEGIN { q = ENVIRON["Q"] }
          !done && $2 ~ /^- \[[ \/]\]/ && (exact ? $2 == q : (index($2, "id:" q " ") || index($1, q))) {
            done = 1
            if (verb == "unstart") {
              if (sub(/^- \[\/\]/, "- [ ]", $2)) print "unstarted " $2 > out; else print "unchanged " $2 > out
            } else if ($2 ~ /^- \[\/\]/) print "unchanged " $2 > out
            else {
              sub(/^- \[ \]/, "- [/]", $2); print "started " $2 > out
              if (n != "" && $2 !~ /id:/) { id = "gm-" (n + 1); $2 = $2 " <!-- id:" id " -->"; print "  id:" id > out }
            }
          }
          { print }' "$f" > "$f.new" && mv "$f.new" "$f"
        [ -f "$f.out" ] || { echo "no open task matches" >&2; exit 1; }
        cat "$f.out"; rm -f "$f.out" ;;
      done)   # closed rows leave `list`, as the real board's do; $NOTES_FIXTURE/ptask.done.fail refuses with its text
        [ ! -f "$NOTES_FIXTURE/ptask.done.fail" ] || { cat "$NOTES_FIXTURE/ptask.done.fail" >&2; exit 1; }
        Q="${args[3]}" awk -F'\t' -v OFS='\t' '
          !hit && $2 ~ /^- \[[ \/]\]/ && (index($2, "id:" ENVIRON["Q"] " ") || index($1, ENVIRON["Q"])) { hit = 1; sub(/^- \[[ \/]\]/, "- [x]", $2) }
          { print }' "$f" > "$f.new" && mv "$f.new" "$f" ;;
      drop)   # drop <id> --why <why>: ticked, the why in its marker, as the real CLI keeps it
        Q="${args[3]}" W="${args[5]:-}" awk -F'\t' -v OFS='\t' '
          !hit && $2 ~ /^- \[[ \/]\]/ && index($2, "id:" ENVIRON["Q"] " ") { hit = 1; sub(/^- \[[ \/]\]/, "- [x]", $2); sub(/ -->/, " dropped: " ENVIRON["W"] " -->", $2) }
          { print }' "$f" > "$f.new" && mv "$f.new" "$f" ;;
      reopen)   # reopen --why <why> <id>: the closed row back to open, its drop stamp off; the real CLI refuses it with no --why
        [ "${args[3]:-}" = --why ] || { echo "error: the following required arguments were not provided: --why <WHY>" >&2; exit 2; }
        Q="${args[5]}" awk -F'\t' -v OFS='\t' '
          !hit && index($2, "id:" ENVIRON["Q"] " ") { hit = 1; sub(/^- \[x\]/, "- [ ]", $2); sub(/ dropped: [^>]*-->/, " -->", $2) }
          { print }' "$f" > "$f.new" && mv "$f.new" "$f" ;;
      owner)   # owner <id> <agent|human> [--detail LINE]... ($F/owner.fail.<id> refuses it with no physical key, exit 4 as notes' human_door does; owner.broken.<id> exit 1): the open row goes to that owner's rows, id kept, an #owner/ tag it
        # carries retagged (calls.log has the details); the stub keeps each owner's rows in its own file, as the feed's lane
        Q="${args[3]}"; to="${args[4]}"; src="$F/rows.$p.$([ "$to" = agent ] && echo human || echo agent)"
        [ ! -f "$F/owner.broken.$Q" ] || exit 1
        [ ! -f "$F/owner.fail.$Q" ] || [[ " ${args[*]} " == *" capability: physical "* ]] || { echo "$Q: no capability line" >&2; exit 4; }
        hit=$(Q="$Q" awk -F'\t' '$2 ~ /^- \[[ \/]\]/ && index($2, "id:" ENVIRON["Q"] " ")' "$src" 2>/dev/null | head -n 1)
        [ -n "$hit" ] || { echo "no open task $Q" >&2; exit 1; }
        printf '%s\n' "$hit" | sed -E "s,#owner/(human|agent),#owner/$to," >> "$F/rows.$p.$to"
        Q="$Q" awk -F'\t' '!(index($2, "id:" ENVIRON["Q"] " "))' "$src" > "$src.new" && mv "$src.new" "$src"
        # as notes does (rehome_items), an active queue item on the row follows it to the new owner
        agent-queue rehome "$Q" --from "$p" --board "$p" --owner "$to" >/dev/null 2>&1 || true ;;
      retire) exec "${0%/*}/notes-retire" "$f" "${args[@]:3}" ;;   # stub_notes_retire
      tag)   # tag (--add|--remove <tag>)... <id>: an added tag goes in ahead of the row's marker
        for ((k = 3; k + 1 < ${#args[@]}; k += 2)); do
          Q="${args[-1]}" OP="${args[k]}" T="${args[k + 1]}" awk -F'\t' -v OFS='\t' '
            !done && index($2, "id:" ENVIRON["Q"] " ") { done = 1
              if (ENVIRON["OP"] == "--add") sub(/ <!--/, " #" ENVIRON["T"] " <!--", $2)
              else if (i = index($2, " #" ENVIRON["T"] " ")) $2 = substr($2, 1, i - 1) substr($2, i + length(ENVIRON["T"]) + 2) }
            { print }' "$f" > "$f.new" && mv "$f.new" "$f"
        done ;;
    esac ;;
esac
EOF
  stub_mode "$SANDBOX/bin/notes"
}

# stub_notes_log -- the notes stub's `log` and `ingest record` ($SANDBOX/bin/notes-log, which stub_notes hands both to, with the args it parsed):
# `log` prints log.jsonl (fails once log.fail exists), filtered on --stage and --action as notes does; `ingest record` appends one event to it.
stub_notes_log() {
  cat > "$SANDBOX/bin/notes-log" <<'EOF'
#!/usr/bin/env bash
F="$NOTES_FIXTURE"; args=("$@")
case "${args[0]}" in
  log)   # --stage and --action filter as notes does; the window and the other filters are the reader's own
    [ ! -f "$F/log.fail" ] || exit 2
    # notes takes --from and --to with --steps only (clap refuses them alone), so a reader that passes one fails here too
    [[ " ${args[*]} " != *" --from "* && " ${args[*]} " != *" --to "* ]] || [[ " ${args[*]} " == *" --steps "* ]] || { echo "error: --steps is required" >&2; exit 2; }
    [ -f "$F/log.jsonl" ] || exit 0
    st=''; ac=''; for ((i = 1; i < ${#args[@]}; i++)); do case "${args[i]}" in --stage) st="${args[i+1]}" ;; --action) ac="${args[i+1]}" ;; esac; done
    jq -c --arg s "$st" --arg a "$ac" 'select(($s == "" or .stage == $s) and ($a == "" or .action == $a))' "$F/log.jsonl" ;;
  ingest)   # `ingest record --<field> <value>... -- <text>`: one event, stamped now, appended to log.jsonl
    [ "${args[1]}" = record ] || exit 0
    set -- "${args[@]:2}"; j=$(jq -nc --arg ts "$(date --iso-8601=seconds)" '{ts: $ts}')
    while [ $# -gt 1 ]; do j=$(jq -c --arg k "${1#--}" --arg v "$2" '.[$k] = $v' <<<"$j"); shift 2; done
    jq -c --arg t "${1:--}" '.text = $t' <<<"$j" >> "$F/log.jsonl" ;;
esac
EOF
  stub_mode "$SANDBOX/bin/notes-log"
}

# stub_notes_retire -- the notes stub's `ptask <p> [--owner agent] retire` ($SANDBOX/bin/notes-retire <rows file> <args after retire>):
# `--origin <o> [--within <prefix>] --keep <cause>... [--dry-run]` ticks each open [ ] row of that origin whose cause is under
# the prefix and not kept (dry run: prints `would retire <id> (cause <c>)` and changes nothing), as notes does.
stub_notes_retire() {
  cat > "$SANDBOX/bin/notes-retire" <<'EOF'
#!/usr/bin/env bash
f=$1; shift; o= w= keep=" " dry=0
while [ $# -gt 0 ]; do case $1 in --origin) o=$2; shift ;; --within) w=$2; shift ;; --keep) ;; --dry-run) dry=1 ;; *) keep+="$1 " ;; esac; shift; done
awk -F'\t' -v OFS='\t' -v o="$o" -v w="$w" -v keep="$keep" -v dry="$dry" '{
    c = match($2, / cause:[^ ]+/) ? substr($2, RSTART + 7, RLENGTH - 7) : ""
    if ($2 ~ /^- \[ \]/ && index($2, " origin:" o " ") && c != "" && index(c, w) == 1 && !index(keep, " " c " ")) {
      match($2, /id:[^ ]+/); id = substr($2, RSTART + 3, RLENGTH - 3)
      if (dry) print "would retire " id " (cause " c ")"; else sub(/^- \[ \]/, "- [x]", $2)
    }
    if (!dry) print }' "$f" > "$f.out"
if [ "$dry" = 1 ]; then cat "$f.out"; rm -f "$f.out"; else mv "$f.out" "$f"; fi
EOF
  stub_mode "$SANDBOX/bin/notes-retire"
}

# dispatch_started <date -d time> <item> [origin] -- a dispatch `started` event at that time in the record `notes log` prints.
dispatch_started() {
  jq -nc --arg ts "$(date -d "$1" --iso-8601=seconds)" --arg i "$2" --arg o "${3:-hand}" \
    '{ts: $ts, stage: "dispatch", action: "started", from: "app", item: $i, to: "agents:s", why: "origin=\($o) opus on agents", by: "fleet-dispatch", text: $i}' >> "$NOTES_FIXTURE/log.jsonl"
}

# queue_moved <date -d time> <item> <from> <to> -- reap's move of that queue item at that time in the same record (by REAP_BY, reap_move).
queue_moved() {
  jq -nc --arg ts "$(date -d "$1" --iso-8601=seconds)" --arg i "$2" --arg w "$3 -> $4" --arg to "$4" \
    '{ts: $ts, stage: "queue", action: "item-moved", from: "game", item: $i, to: $to, why: $w, by: "fleet-dispatch-reap", text: $i}' >> "$NOTES_FIXTURE/log.jsonl"
}

# project <name> <stage> <repo-dir|-> : a project dir, a registry entry, and a projects line. The
# stage sits on README.md while the listing names summary.md, the shape `notes projects` prints for
# a profile whose index links the summary (bnb): the reader must find the front page itself.
project() {
  mkdir -p "$SANDBOX/sheets/$1"
  printf 'Version: v1.0.0 #%s\n' "$2" > "$SANDBOX/sheets/$1/README.md"
  printf '# %s\n' "$1" > "$SANDBOX/sheets/$1/summary.md"
  printf '%s\t%s\t\tv1.0.0\n' "$1" "$SANDBOX/sheets/$1/summary.md" >> "$NOTES_FIXTURE/projects"
  local m='{"trackers":{},"paths":{}}'; [ -f "$DISPATCH_PROJECT_MAP" ] && m=$(cat "$DISPATCH_PROJECT_MAP")
  if [ "$3" = - ]; then
    jq --arg p "$1" '.trackers[$p] = {repo: null}' <<<"$m" > "$DISPATCH_PROJECT_MAP"
  else
    jq --arg p "$1" --arg d "$3" '.trackers[$p] = {repo: $p} | .paths[$d] = $p' <<<"$m" > "$DISPATCH_PROJECT_MAP"
  fi
}

row() { printf '%s\t%s\n' "$3" "$4" >> "$NOTES_FIXTURE/rows.$1.$2"; }

# trainee_repo <dir> -- a git repo a trainee may see (DISPATCH_TRAINEE_REPOS) with a sensitive-tokens
# list (`secretword`), as the trainee gate (trainee_gate.rs) reads it.
trainee_repo() {
  [ -d "$1/.git" ] || git init -q "$1"
  mkdir -p "$1/.githooks"
  printf '# tokens\n\nsecretword\n' > "$1/.githooks/sensitive-tokens.txt"
  export DISPATCH_TRAINEE_REPOS="$1"
}

# sheet_asks -- agent-ask as the decision sheet and repose_ask use it, over $HOME/.agent/asks/game (plan naur P4): show
# prints an ask; post writes a pending ask from its flags, a "Decision sheet:" question as sheet<N> and any other as
# rep<N>, and prints its id (line and drop run agent-ask's code in process, sheet.rs, over the same files); answer-names prints the answer's first word, lower-cased; decision prints "<question> Answer: <answer>" for
# the human's answer alone. Every call but show, answer-names and decision is logged.
sheet_asks() {
  mkdir -p "$HOME/.agent/asks/game"
  stub agent-ask "$(cat <<'STUB'
d="$HOME/.agent/asks/game" L="$NOTES_FIXTURE/calls.log"
case $1 in
show) cat "$HOME"/.agent/asks/*/"$2".md 2>/dev/null ;;
list) for f in "$d"/*.md; do grep -qx 'status: pending' "$f" 2>/dev/null && tr '\n' '\t' < "$f" && echo; done; exit 0 ;;
answer-names) sed -n "/^answer: /{s///;s/[ :].*//;s/.*/\L&/;p;q;}" "$HOME"/.agent/asks/*/"$2".md ;;
decision) for f in "$HOME"/.agent/asks/*/"$2".md; do
    grep -qx 'status: answered' "$f" 2>/dev/null && grep -qx 'answered_by: human' "$f" &&
      echo "$(sed -n 's/^question: //p' "$f") Answer: $(sed -n 's/^answer: //p' "$f")"
  done; exit 0 ;;
post) printf "agent-ask" >> "$L"; printf " %q" "$@" >> "$L"; echo >> "$L"
  shift; q='' ctx='' kind=question opts=''
  while [ $# -gt 0 ]; do
    case $1 in --) shift; q="$*"; break ;; --context) ctx=$2 ;; --kind) kind=$2 ;; --options) opts=$2 ;; --*) ;; *) q="$*"; break ;; esac
    shift 2
  done
  pre=rep; [[ $q != "Decision sheet:"* ]] || pre=sheet
  n=$(( $(cat "$NOTES_FIXTURE/posts.$pre" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$NOTES_FIXTURE/posts.$pre"
  printf 'id: %s\nstatus: pending\nkind: %s\nquestion: %s\ncontext: %s\n' "$pre$n" "$kind" "$q" "$ctx" > "$d/$pre$n.md"
  [ -z "$opts" ] || printf 'options: %s\n' "$(tr '|' '\n' <<<"$opts" | sed 's/=.*//' | paste -sd'|')" >> "$d/$pre$n.md"
  echo "$pre$n" ;;
esac
STUB
)"
}
# sheet_answer <id> <answer> -- the human answers that ask
sheet_answer() { sed -i "s/^status: .*/status: answered/; \$a answer: $2\nanswered_by: human" "$HOME/.agent/asks/game/$1.md"; }

# board_row <project> <lane> <id> <tags json> <details json> [rank] -- that fixture row as `notes board
# --json` gives it (its raw line from rows.<project>.<lane>), with tags, details and its feed rank (null by default)
board_row() {
  # bounded: a test fixture value
  jq -cn --arg p "$1" --arg l "$2" --arg i "$3" --argjson t "$4" --argjson d "$5" --argjson r "${6:-null}" \
    --arg raw "$(awk -F'\t' -v k="$3" '$1 == k { print $2; exit }' "$NOTES_FIXTURE/rows.$1.$2")" \
    '{profile: "bnb", project: $p, owner: $l, id: $i, state: "open", tags: $t, details: $d, raw: $raw, text: $raw, rank: $r}' \
    >> "$NOTES_FIXTURE/board.rows"
}

# fk <due 0-3> <prio 0 urgent|1 high|2 low> <req 0|1> [created YYYY-MM-DD] -> the feed `rank` notes-cli
# prints for such a row (src/rank.rs Rank::key), so a fixture states what the board would say
fk() {
  local day=0
  [ -z "${4:-}" ] || day=$(( $(date -ud "$4" +%s) / 86400 ))
  echo $(( (($1 * 3 + $2) * 2 + $3) * 1000000 + day ))
}

# ranked <project> <lane> <id> <rank> -- the feed row of a fixture row, with that rank
ranked() { board_row "$1" "$2" "$3" '[]' '[]' "$4"; }

# The tier the fixture worker takes at most.
T='#tier/1'

# line_of <project> <lane> <key> -> the line signature of that fixture row, as candidates computes it
# (nothing when there is no such row, as for the synthetic candidates the picks tests build).
line_of() {
  local text
  text=$(awk -F'\t' -v k="$3" '$1 == k { print $2; exit }' "$NOTES_FIXTURE/rows.$1.$2" 2>/dev/null)
  [ -z "$text" ] || row_sig "$text"
}

# walk_of <row text> -> "worker|nobody" for one agent-lane row, as a walk reads it (walk.rs facts).
walk_of() {
  local -a f; local holds
  holds=$(printf '%s' "?$ROW_US$1$ROW_RS" | dispatch_store row-holds --skip "$DISPATCH_T3_SKIP" --cleanup-not "$DISPATCH_CLEANUP_NOT")
  IFS=$ROW_US read -r -a f <<<"${holds%"$ROW_RS"}"
  IFS=$ROW_US read -r -a f <<<"$(printf '%s' "k$ROW_US$1$ROW_US${f[1]}${ROW_US}1$ROW_US\"\"$ROW_RS" |
    dispatch_store walk-facts --lane agent --file "$DISPATCH_WORKERS" --ceiling "$UNATTENDED_TIER_CEILING")"
  echo "${f[4]}|${f[6]}"
}

# verdict <project> <lane> <key> <verdict> [size] [tier] [area] -- made under the current policy for the row's current text
verdict() {
  mkdir -p "$FLEET_DISPATCH_DIR"
  # bounded: a test fixture value
  jq -cn --arg p "$1" --arg l "$2" --arg k "$3" --arg v "$4" --arg s "${5:-S}" --argjson t "${6:-1}" \
    --arg sig "$(policy_sig)" --arg line "$(line_of "$1" "$2" "$3")" --arg a "${7-$3}" \
    '{project: $p, owner: $l, key: $k, verdict: $v, size: $s, tier: $t, area: $a, clear: true, agent_only: true, capability: "",
      rule: "fits", reason: "r", policy: $sig, line: $line}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

# plan_fixture -- agent rows skipped by each kind of rule, one already planned, one edited since,
# a human row, and one row already waiting on its plan
plan_fixture() {
  printf '%s\n' '- (design) needs a product call' '- (bundle) several tasks' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  local k
  for k in ga-1 ga-2 ga-3 ga-4 ga-5 ga-7; do row game agent "$k" "- [ ] row $k $T <!-- id:$k -->"; done
  row game agent ga-6 "- [ ] row ga-6 #plan $T <!-- id:ga-6 -->"
  row game human gh-1 "- [ ] row gh-1 $T <!-- id:gh-1 -->"
  for k in ga-1 ga-2 ga-4 ga-5 ga-7; do board_row game agent "$k" '[]' '[]'; done
  board_row game agent ga-3 '[]' '["goal: already planned"]'
  board_row game agent ga-6 '["plan"]' '[]'
  board_row game human gh-1 '[]' '[]'
  rule() { verdict game "$1" "$2" skip; jq -c --arg r "$3" 'if .key == "'"$2"'" then .rule = $r else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  rule agent ga-1 unclear; rule agent ga-2 design; rule agent ga-3 unclear; rule agent ga-5 unclear
  rule agent ga-7 bundle; rule human gh-1 unclear
  # ga-2 is a design skip the judge says needs a person, so it keeps the human exit
  jq -c 'if .key == "ga-2" then .agent_only = false | .capability = "taste" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  verdict game agent ga-4 dispatch
  # ga-5 was edited after its verdict
  sed -i 's/row ga-5/row ga-5 now longer/' "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/board.rows"
  for k in ga-1 ga-2 ga-4 ga-5 ga-7; do board_row game agent "$k" '[]' '[]'; done
  board_row game agent ga-3 '[]' '["goal: already planned"]'
  board_row game agent ga-6 '["plan"]' '[]'
  board_row game human gh-1 '[]' '[]'
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
}

board_workers() {
  echo '{"board": {"max_tier": 2}}' > "$DISPATCH_WORKERS"
}

# c_area <key> <feed rank>: a candidate on project game
# bounded: a test fixture value
c_area() { jq -cn --arg k "$1" --argjson fr "$2" '{profile: "bnb", project: "game", stage: "beta", owner: "agent", key: $k, frank: $fr, tier: 2, line: ""}'; }

# task_item <slug> <session> <state> <project> <task text> -- a queue item whose task text names paths.
# worktree_changing <name> <file>... -- a git worktree under $HOME/.worktrees that differs from its origin in those files, as its PR will list them.
task_item() { started_item "$1" "${2:-}" '' '' '' "${3:-queued}" "${4:-agent-runtime}"; sed -i "\$s|.*|$5|" "$AGENT_QUEUE_DIR/${3:-queued}"/*-"$1".md; }
worktree_changing() {
  local wt="$HOME/.worktrees/$1" f; shift
  git init -q -b main "$SANDBOX/origin-$$" 2>/dev/null || true
  git -C "$SANDBOX/origin-$$" -c user.email=t@t -c user.name=t commit -q --allow-empty -m base 2>/dev/null || true
  # cut before started_item's `started:`, so the tree is that item's own (locks.rs own_worktree)
  GIT_COMMITTER_DATE=2026-11-01T00:00:00Z git clone -q "$SANDBOX/origin-$$" "$wt" 2>/dev/null
  for f in "$@"; do mkdir -p "$wt/${f%/*}"; echo x > "$wt/$f"; done
}

# kinds_match <kinds.json> -- its keys are notes-cli's ROW_TYPES, no more and no fewer, and every
# entry carries the fields dispatch and shepherd read
kinds_match() {
  local types keys
  types=$(sed -n '/const ROW_TYPES/,/];/p' "$REPO_ROOT/.local/src/notes-cli/src/projects/shape.rs" | grep -oE '"[a-z]+"' | tr -d '"' | sort)
  [ -n "$types" ] || { echo "no ROW_TYPES read from projects/shape.rs"; return 1; }
  keys=$(jq -r 'keys[]' "$1" | sort)
  [ "$types" = "$keys" ] || { echo "kinds.json keys differ from ROW_TYPES:"; diff <(echo "$types") <(echo "$keys"); return 1; }
  jq -e 'to_entries | all(.value | (.rank | type) == "number" and (.entry | type) == "string"
    and (.rung | IN("build", "propose", "human")) and (.exit | type) == "string"
    and (.enabled | type) == "boolean" and (.human_only // false | type) == "boolean" and (.trainee // false | type) == "boolean")' "$1" >/dev/null || { echo "an entry lacks a field"; return 1; }
  # The project's stage decides where a row dispatches (dispatchable), so no kind repeats it.
  jq -e 'to_entries | all(.value | has("stages") or has("off") | not)' "$1" >/dev/null || { echo "an entry has stages or off: the stage is dispatchable's"; return 1; }
}

# --- run ---------------------------------------------------------------------------------

game_ready() {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
}

# refuses <text>: this pass stopped at a gate and said so, with everything else passing.
refuses() {
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial "$1"
  assert_not_called 'wt new'
  assert_not_called 'judge called'
}

# room_on_floor: the one account's verdict refuses it for its pace alone, so it has room only while
# a floor lifts the pace reason.
room_on_floor() {
  acct alt:pace:/home/u/.claude-personal
}

# red_held_machine -- a machine held by fleet-assess and load, the account past its weekly pace alone: as
# Unity CI held reds on 2026-11-06 (load 1.4x, 96.5 C). No floor lifts it (plan floors-obey-load P1).
red_held_machine() {
  project game beta "$SANDBOX/repos/game"
  room_on_floor
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
}

# finding <rule> <scope> [repos json] [bind] -- one finding row fleet-bench reports as firing now
# bounded: a test fixture value
finding() { jq -cn --arg r "$1" --arg s "$2" --argjson repos "${3:-null}" --arg b "${4:-}" --argjson e "$(date +%s)" '{rule: $r, scope: $s, repos: $repos, epoch: $e} + (if $b == "" then {} else {bind: $b} end)'; }
# findings <row>... -- fleet-bench reports exactly those rows
findings() { printf '%s\n' "$@" > "$SANDBOX/findings.out"; stub fleet-bench "cat '$SANDBOX/findings.out'"; }

# two_items: a game item at the head of the queue and an app item behind it, both the human's
two_items() {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug fix-game --priority high "fix the game"
  agent-queue add --project app --slug fix-app --priority low "fix the app"
}

# cluster_red <projects>: those projects are cluster work and the k3s cluster reads red, so their items wait
# (the hold scoped to a project).
cluster_red() {
  export DISPATCH_CLUSTER_PROJECTS="$1"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
}

# held_game_app_row: a game queue item a red cluster holds, and an app board row it does not
held_game_app_row() {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project game --slug fix-game --priority high "fix the game"
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  verdict app human 'fix app crash' dispatch
  cluster_red game
}

# state_counts <jq filter> -- that filter over the fleet state document's counts, as live_total reads them.
state_counts() { "$REPO_ROOT/.local/bin/fleet-dispatch" store live-counts --file "$FLEET_STATE_FILE" | jq -c "$1"; }

# fleet_state <live sessions> [<age in minutes>] -- the fleet state document fleet-sessions writes,
# holding that many live sessions, written that long ago. On top sit a parked, a finished, the
# shepherd's session and a codex and an opencode run, which the live count never holds.
fleet_state() {
  # bounded: a test fixture value
  jq -cn --argjson n "$1" --argjson at "$((EPOCHSECONDS - ${2:-0} * 60))" \
    '{generated_epoch: $at, vocab: {finished: ["DONE", "LANDED"]},
      sessions: ([range($n) | {target: "hub/s:\(.)", bucket: "WORKING"}]
        + [{target: "lab/p", bucket: "PARKED"}, {target: "lab/d", bucket: "DONE"}, {target: "hub/sh", bucket: "WORKING", labels: ["shepherd"]},
           {target: "lab/cx", bucket: "WORKING", account: "codex"}, {target: "razer-laptop@lab/oc", bucket: "WORKING", account: "opencode"}])}' > "$FLEET_STATE_FILE"
}

# dispatch_sessions <n> [<minutes old>]: fleet_state's sessions, each started by dispatch.
dispatch_sessions() {
  fleet_state "$@"
  jq -c '.sessions |= map(. + {by: "dispatch"})' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
}

# line_state <working> <waiting> <project>: fleet_state's <working> sessions plus <waiting> of <project> whose
# background shell is a gate waiting its landing turn (open_job queue, fleet-sessions live_wait).
line_state() {
  fleet_state "$1"
  # bounded: a test fixture value
  jq -c --argjson q "$2" --arg p "$3" '.sessions += [range($q) | {target: "lab/q:\(.)", bucket: "WORKING", project: $p, open_job: "queue"}]' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
}

# outcome: what the pass told fleet-liveness, through the real agent-proof.sh the sandbox links.
# agentctl calls a run that says nothing STALLED.
outcome() { cat "$HOME/.local/state/agentctl/fleet-dispatch/last-outcome" 2>/dev/null; }

# 5 run units held by two heavy and one light live session, and memory for one more.
five_of_six_units() {
  project game beta "$SANDBOX/repos/game"
  run_room 1
  local s
  for s in h1 h2 l1; do started_item "$s" "lab:game-agent-$s" run "area-$s"; done
  sed -i '/^mode:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-h1.md "$AGENT_QUEUE_DIR"/running/*-h2.md
  printf 'game-agent-h1\ngame-agent-h2\ngame-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
}

# --- parks: the stub a full-fleet test asserts no park against ---------------------------------

# park_stub -- claude-acct park and unpark log to calls.log; park writes the ledger claude-acct would
# (session, server, why, for), unpark removes it, and park.refuse makes park refuse as a busy session.
# Every other verb goes to the acct stub.
park_stub() {
  memory_moves
  mv "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude-acct-room"
  stub claude-acct 'P="${CLAUDE_ACCT_PARKED_DIR:-$HOME/.agent/parked}"
case "$1" in
  park) echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"
        [ ! -e "$NOTES_FIXTURE/park.refuse" ] || { echo "claude-acct: park ${2#*/}: busy mid-turn; park it once the turn ends" >&2; exit 1; }
        mkdir -p "$P"; printf "session=%s\nserver=%s\nwhy=%s\nfor=%s\nparked=%s\n" "${2#*/}" "${2%%/*}" "$4" "$6" "$(date +%s)" > "$P/${2#*/}"; memory-moves 1 ;;
  unpark) echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; rm -f "$P/$2"; memory-moves -1 ;;
  *) exec claude-acct-room "$@" ;;
esac'
}

# six_of_six_units -- five_of_six_units plus a low light runner session, l2: every unit is held.
six_of_six_units() {
  five_of_six_units
  run_room 0
  started_item l2 lab:game-agent-l2 run area-l2
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-l2.md
  echo game-agent-l2 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
}

# ledger <session> <why> -- a park ledger as claude-acct writes it, parked at epoch 1.
ledger() {
  mkdir -p "$HOME/.agent/parked"
  printf 'session=%s\nserver=lab\nwhy=%s\nparked=1\n' "$1" "$2" > "$HOME/.agent/parked/$1"
}

# --- reap --------------------------------------------------------------------------------

# approved_plan <name> <session> [phases] -- a plan file and its ledger line, as agent-queue plan-approved writes it.
approved_plan() {
  export PLAN_LEDGER="$SANDBOX/approved.jsonl"
  printf '# Plan\n\n## Phases\n\n%b\n' "${3:-- [x] one\n- [ ] two\n- [ ] three}" > "$SANDBOX/$1.md"
  # bounded: a test fixture value
  jq -nc --arg p "$SANDBOX/$1.md" --arg s "$2" --argjson e "$(date +%s)" \
    '{epoch: $e, plan: $p, project: "game", session: $s, cwd: "/x"}' >> "$PLAN_LEDGER"
}

# plan_row_task <plan> -- the brief a plan row carries: the plan's absolute path in one fixed sentence, which fleet-dispatch's promote reads
# back by its lead (LEAD in links_rules.rs and hold.rs) to file the chain of a row left open.
# plans_loose [plan] -- the loose rows of one plan, or of every unheld plan of the ledger, as fleet-dispatch's reconcile_loose reads them.
plans_loose() {
  if [ $# -gt 0 ]; then agent-queue store plans-loose -- "$1"
  else agent-queue store plans-loose --ledger "$PLAN_LEDGER" --days "${PLAN_LEDGER_DAYS:-30}" --cut "$PLAN_CUTOVER_EPOCH"; fi
}
# plan_open_loose_rows <plan> -- the ids of its loose rows; fails when the board or the chain log cannot be read.
plan_open_loose_rows() {
  local out
  out="$(plans_loose "$1")" || return 1
  [ -z "$out" ] || jq -r .row <<<"$out"
}
# plans_unheld / plans_orphaned -- the ledger's plans no session holds, and those with open phases nothing carries, with fleet-dispatch's flags.
plans_unheld() { agent-queue store plan-unheld --ledger "$PLAN_LEDGER" --days "${PLAN_LEDGER_DAYS:-30}" --quiet-min "${PLAN_QUIET_MIN:-60}"; }
plans_orphaned() { local u; u=$(plans_unheld) || return $?; agent-queue store plan-orphaned <<<"$u"; }

plan_row_task() {
  printf "Run the open phases of the approved plan %s in order, one PR each, marking each done in the plan's ## Phases." "$1"
}

# codex_run <slug>... -- each a live `agent-codex run` process with AGENT_QUEUE_ITEM=<slug>, as pgrep and
# /proc show it to process_run_live.
codex_run() {
  local slug pid=4000 pids=''
  export DISPATCH_PROC="$SANDBOX/proc"
  for slug in "$@"; do
    pid=$((pid + 1)); pids="$pids $pid"
    mkdir -p "$DISPATCH_PROC/$pid"; printf 'HOME=/x\0AGENT_QUEUE_ITEM=%s\0' "$slug" > "$DISPATCH_PROC/$pid/environ"
  done
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-codex (run|resume)\" ] || exit 2; for p in $pids; do echo \$p; done"
}

# --- tier 3 behind the red-fix gate (dispatch/picks.rs) ---

# t3_taken -> the tier-3 rows a session may take, a JSON line each, in rank order.
t3_taken() { picks_store day-ranked '' | jq -c '.[]'; }

# picks <candidates> <room> -> the day rows a session may take, one an area, at most <room>, in rank order.
picks() {
  [ "$2" -gt 0 ] && [ -n "$1" ] || return 0
  (walk_env; export TRIAGE_ROUTES; dispatch_store picks --room "$2" <<<"$1")
}

# all_open -> candidates without the judged filter: every open, eligible row.
all_open() { VERDICTS=/dev/null cmd_candidates; }

# unjudged_rows -> the rows the judge has yet to read, a JSON line each, as a dry fill lists them.
unjudged_rows() { cmd_fill --dry-run --json | jq -c 'select(.state == "unjudged")'; }

# settings_unread -- a malformed live dispatch setting: every native read of the conf fails from here on, while the
# board walk, which reads no conf, still answers. So the picks fail and the judge's read does not.
settings_unread() {
  export SETTINGS_OVERRIDES="$SANDBOX/bad-overrides"
  echo 'dispatch.no_such_key|x|||' > "$SETTINGS_OVERRIDES"
}

# pr_lane_ready: the agent-runtime board, every gate passing.
pr_lane_ready() {
  project agent-runtime alpha "$SANDBOX/repos/app"
}

# pr_lane_verdict <key> [area] [fits] [size] [project] -- a tier-3 verdict under the current policy for the
# row's text: a dispatch, the tier-3 gate's to take, or with fits false an unclear skip
pr_lane_verdict() {
  mkdir -p "$FLEET_DISPATCH_DIR"
  # bounded: a test fixture value
  jq -cn --arg p "${5:-agent-runtime}" --arg k "$1" --arg a "${2-$1}" --argjson fits "${3:-true}" --arg s "${4:-S}" --arg sig "$(policy_sig)" \
    --arg line "$(line_of "${5:-agent-runtime}" agent "$1")" \
    '{project: $p, owner: "agent", key: $k, verdict: (if $fits then "dispatch" else "skip" end), size: $s, tier: 3, area: $a,
      clear: $fits, agent_only: true, rule: (if $fits then "fits" else "unclear" end), reason: "tier 3", policy: $sig, line: $line}' \
    >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
}

state_of() { awk -F'\t' -v k="$1" '$1 == k { print substr($2, 1, 5) }' "$NOTES_FIXTURE/rows.agent-runtime.agent"; }

# pr_lane_keys -> the fixture names of the rows behind the queued tier-3 PR items (not the cleanup ones), sorted.
pr_lane_keys() {
  local id
  agent-queue list --json --state queued,held | jq -r 'select(((" " + (.tags // "") + " ") as $t | ($t | contains(" tier3 ")) and (($t | contains(" cleanup ")) | not))) | .from | ltrimstr("board:agent-runtime:")' |
    while read -r id; do awk -F'\t' -v q="id:$id " 'index($2, q) { print $1 }' "$NOTES_FIXTURE/rows.agent-runtime.agent"; done | sort | paste -sd, -
}

fill() { run "$REPO_ROOT/.local/bin/fleet-dispatch" fill "$@"; }

# --- the queue ---------------------------------------------------------------------------

qfield() { awk -v k="$2: " '$0 == "---" { exit } index($0, k) == 1 { print substr($0, length(k) + 1) }' "$1"; }
qitem() { ls "$AGENT_QUEUE_DIR"/"$1"/*-"$2".md 2>/dev/null; }

# pr_item <state> -- a board item on a gone session, its PR o/game#12 in <state> per the gh stub,
# its row started, and the project's checkout a real clone whose origin/main holds one commit (OID).
pr_item() {
  # Named o/game.git: so_pr_dir trusts a checkout only when a remote has the ref's repo name.
  git init -q --bare "$SANDBOX/o/game.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "fix crash (#12)"
  git -C "$SANDBOX/repos/game" remote add origin "$SANDBOX/o/game.git"
  git -C "$SANDBOX/repos/game" push -q origin HEAD:main
  OID=$(git -C "$SANDBOX/repos/game" rev-parse HEAD)
  project game beta "$SANDBOX/repos/game"
  row game agent 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  agent-queue set fix-crash pr=o/game#12 owner=agent >/dev/null
  printf '%s %s\n' "$1" "${2:-$OID}" > "$NOTES_FIXTURE/pr.state"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; [ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state"'
}

# fj_item <state> <status> [merge sha] -- pr_item's fix-crash on fj_checkout's Forgejo checkout. Forgejo's API
# answers PR 12 as <state> (open, closed, merged) at head h1, with one check of <status> beside a green one.
fj_item() {
  pr_item OPEN
  fj_checkout
  fj_pr "$1" "${3:-}"
  jq -cn --arg s "$2" '[{id: 2, status: $s, context: "checks / test"}, {id: 1, status: "success", context: "checks / lint"}]' > "$NOTES_FIXTURE/fj.status"
}
# fj_checkout -- pr_item's checkout made one whose canonical forge is Forgejo, as home-config is: it commits the
# mirror workflow, its `forgejo` remote is on a listed host and origin is the GitHub mirror, where gh finds no PR.
# Forgejo's API answers PR 12 from fj.pr, its head's statuses from fj.status and its comments from fj.comments.
fj_checkout() {
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example.test/o/game.git
  # merge proof reads the forgejo remote's main, as fetched; https is refused, so its fetch leaves it as set here
  git -C "$SANDBOX/repos/game" update-ref refs/remotes/forgejo/main "$OID"
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test GIT_ALLOW_PROTOCOL=file
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; printf "%s %s\n" "$url" "$(cat)" >> "$NOTES_FIXTURE/fj.auth"
case "$url" in */pulls/12) cat "$NOTES_FIXTURE/fj.pr" ;; */commits/*/statuses*) cat "$NOTES_FIXTURE/fj.status" ;;
  */issues/12/comments*) cat "$NOTES_FIXTURE/fj.comments" ;; *) exit 22 ;; esac'
}
# fj_pr <state> [merge sha] [body] -- what Forgejo's API says of PR 12
fj_pr() {
  jq -cn --arg st "$1" --arg m "${2:-$OID}" --arg b "${3:-Item: fix-crash}" '{number: 12, body: $b,
    state: (if $st == "open" then "open" else "closed" end), merged: ($st == "merged"),
    merge_commit_sha: (if $st == "merged" then $m else null end), head: {sha: "1111111111111111111111111111111111111111"}}' \
    > "$NOTES_FIXTURE/fj.pr"
}

# fix_ended <head> <ci> [mergeable red-runs red-jobs] -- the fix-crash item's PR now reads OPEN at <head> with
# checks <ci> (and, given, the PR_STATE line's last three fields), and the item is back in review/ with a session
# that is gone, as a fix-ci session leaves it when it ends.
# promote_back [tags] -- pr_item's row promoted again once the answer cleared its gate: dispatch's add --from
# reopens the item it went back with, its PR and stamps kept, the promote's tags (the answer's ask:) added (ar-11992).
promote_back() {
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' AGENT_QUEUE_START=0 agent-queue add --project game --from 'board:game:fix crash' --slug fix-crash ${1:+--tags "$1"} "fix crash" >/dev/null
}

fix_ended() {
  printf 'OPEN - %s %s%s\n' "$1" "$2" "${3:+ $3 ${4:--} ${5:--}}" > "$NOTES_FIXTURE/pr.state"
  [ "$(agent-queue show fix-crash --json | jq -r .state)" = review ] && return 0
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review >/dev/null
}

# steps_gh -- pr_item's gh, plus the PR's rollup ($NOTES_FIXTURE/rollup.json, `pr view --json statusCheckRollup -q .`),
# `gh api .../actions/jobs/<id> --jq <filter>` answering $NOTES_FIXTURE/job.<id> and `gh api .../check-runs/<id>/annotations`
# answering $NOTES_FIXTURE/ann.<id> (ann writes one); a job with no file is one gh cannot read.
# lost_rollup <head> <step conclusions of job 11>... writes them, the rollup at <head>: shard job 11 and the aggregate gate job 13 of run 101 failed,
# lint passed; job 11 ran those steps (none: its runner was lost before it began) and failed a test, the gate ran two and failed on its needs.
steps_gh() {
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in
api\ */actions/jobs/*) id=${2##*/}; [ -f "$NOTES_FIXTURE/job.$id" ] || exit 1; jq -r "$4" "$NOTES_FIXTURE/job.$id" ;;
api\ */check-runs/*/annotations*) id=${2#*check-runs/}; id=${id%%/*}; [ -f "$NOTES_FIXTURE/ann.$id" ] || exit 1; cat "$NOTES_FIXTURE/ann.$id" ;;
*"--json headRefOid,statusCheckRollup -q ."*) cat "$NOTES_FIXTURE/rollup.json" ;;
*) [ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state" ;;
esac'
}
lost_rollup() {
  local head=$1; shift
  jq -cn --arg h "$head" '[["fast (1/2)", "FAILURE", 11, "10:00:00", "10:10:00"], ["lint", "SUCCESS", 12, "10:00:00", "10:01:00"], ["gate", "FAILURE", 13, "10:10:05", "10:10:09"]]
    | {headRefOid: $h, statusCheckRollup: map({__typename: "CheckRun", name: .[0], workflowName: "shell tests", status: "COMPLETED", conclusion: .[1],
        startedAt: "2026-12-07T\(.[3])Z", completedAt: "2026-12-07T\(.[4])Z", detailsUrl: "https://github.com/o/game/actions/runs/101/job/\(.[2])"})}' > "$NOTES_FIXTURE/rollup.json"
  jq -cn '{conclusion: "failure", steps: [$ARGS.positional[] | {name: "s", conclusion: .}]}' --args "$@" > "$NOTES_FIXTURE/job.11"
  jq -cn '{conclusion: "failure", steps: [{name: "s", conclusion: "success"}, {name: "t", conclusion: "failure"}]}' > "$NOTES_FIXTURE/job.13"
  ann 11 'not ok 3 a pane keeps its title'
  ann 13 'a shell tests job ended failure'
}
# codex_end_item <thread> <last turn event: json payload> [elapsed seconds] -- a Codex item on a gone session
# with no PR, its thread's rollout ending in that event, and a model-lane run for it. The launcher's
# timeout is 7200s. model-lane records its calls, so a test reads which outcome was filed.
codex_end_item() {
  local d="$HOME/.codex/sessions/2026/11/09"
  mkdir -p "$d" "$HOME/.local/lib"
  cp "$REPO_ROOT/.local/lib/codex-rollout.jq" "$HOME/.local/lib/codex-rollout.jq"
  CODEX_SESSIONS="$HOME/.codex/sessions"; CODEX_ROLLOUT_JQ="$HOME/.local/lib/codex-rollout.jq"
  jq -n '{harnesses: {codex: {source: "codex", end_classifier: "codex", headless: true, resume: true, timeout_min: 120, models: {sol: "gpt-6.1-sol"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  # bounded: a test fixture value
  jq -cn --argjson e "$2" --arg first "$(date -u -d @1794200000 +%FT%T.000Z)" --arg last "$(date -u -d "@$((1794200000 + ${3:-60}))" +%FT%T.000Z)" \
    '{timestamp: $first, type: "event_msg", payload: {type: "task_started"}},
     {timestamp: $last, type: "event_msg", payload: {type: "token_count"}},
     (if $e == null then empty else {timestamp: $last, type: "event_msg", payload: $e} end)' > "$d/rollout-2026-11-09T07-33-20-$1.jsonl"
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  project game beta "$SANDBOX/repos/game"
  started_item cx lab:game-agent-1 run
  agent-queue set cx agent=codex lane_run=r-cx >/dev/null; agent-queue claim cx --sid "$1" >/dev/null
}

# oc_session <session> <last assistant row: finish|error type|-> [elapsed seconds] -- that session in a fixture
# opencode.db at fleet-dispatch's default path under $HOME (OC_DB, beside its OC_SESSION_JQ): a user row, then
# an assistant row ending as given ("-" is neither).
oc_session() {
  local db="$HOME/.local/share/opencode/opencode.db" finish etype
  mkdir -p "$HOME/.local/lib" "${db%/*}"
  cp "$REPO_ROOT/.local/lib/opencode-session.jq" "$HOME/.local/lib/opencode-session.jq"
  OC_SESSION_JQ="$HOME/.local/lib/opencode-session.jq"; OC_DB="$db"
  IFS='|' read -r finish etype <<<"$2"
  rm -f "$db"
  sqlite3 "$db" "CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
    INSERT INTO session_message VALUES ('m1', '$1', 'user', 1, 1794200000000, 1794200000000, '{\"text\":\"brief\"}');
    INSERT INTO session_message VALUES ('m2', '$1', 'assistant', 2, 1794200001000, $((1794200000000 + ${3:-60} * 1000)),
      json_object('finish', nullif('${finish:--}', '-'), 'error', CASE WHEN '${etype:--}' = '-' THEN NULL ELSE json_object('type', '$etype') END));"
}

# oc_end_item <session> <last assistant row: finish|error type|-> [elapsed seconds] -- an opencode item (harness
# go, timeout 7200s) on a gone session with no PR, its session as oc_session writes it, and a model-lane run for it.
oc_end_item() {
  oc_session "$@"
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", max_tier: 1, headless: true, timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  project game beta "$SANDBOX/repos/game"
  started_item oc lab:game-agent-1 run
  agent-queue set oc agent=go lane_run=r-oc >/dev/null; agent-queue claim oc --sid "$1" >/dev/null
}

# ── orphan rows: started with no queue item ─────────────────────────────────
# orphan_seen <project> <key> <hours ago> -- reap first saw that agent row orphaned that long ago.
orphan_seen() {
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'bnb\t%s\t%s\t%s\n' "$1" "$2" "$(( $(date +%s) - $3 * 3600 ))" >> "$FLEET_DISPATCH_DIR/orphans.tsv"
}

# landed_item <state> [pr] -- pr_item's item closed ok by its own session with no merged: recorded,
# as a --pr-only run left it before agent-queue refused that close (the store still holds those):
# the row stays started and no active item names it. The row file and calls.log are put back after the
# move, which now closes the row of an ok close with no PR.
landed_item() {
  pr_item "$1"
  agent-queue set fix-crash pr= >/dev/null
  cp "$NOTES_FIXTURE/rows.game.agent" "$SANDBOX/rows.kept"
  agent-queue move fix-crash done --status ok >/dev/null
  mv "$SANDBOX/rows.kept" "$NOTES_FIXTURE/rows.game.agent"
  sed -i '/--proof item:fix-crash/d' "$NOTES_FIXTURE/calls.log"
  agent-queue set fix-crash "pr=${2:-o/game#12}" >/dev/null
}

# bare_pr <body> -- landed_item with pr=12, and a gh that runs its real -q filter over a merged PR with
# that body, so the filter itself is under test.
bare_pr() {
  landed_item MERGED 12
  jq -n --arg o "$OID" --arg b "$1" '{state: "MERGED", mergeCommit: {oid: $o}, body: $b}' > "$NOTES_FIXTURE/pr.json"
  gh_script 'printf "gh %s in %s\n" "$(tr "\n" " " <<<"$*")" "$PWD" >> "$NOTES_FIXTURE/calls.log"; jq -r "${@: -1}" "$NOTES_FIXTURE/pr.json"'
}

# --- starved -----------------------------------------------------------------------------

# queued_item <slug> <priority> <queued> [tags] [after]
queued_item() {
  local d="$AGENT_QUEUE_DIR/queued"; mkdir -p "$d"
  {
    printf 'slug: %s\nproject: game\nmode: oneshot\npriority: %s\nfrom: human\nagent: claude\nqueued: %s\n' "$1" "$2" "$3"
    [ -z "${4:-}" ] || printf 'tags: %s\n' "$4"
    [ -z "${5:-}" ] || printf 'after: %s\n' "$5"
    printf -- '---\n%s\n' "$1"
  } > "$d/20261103-100000-$1.md"
}

# units_left <here> [<workers>]: the last pass's headroom, that many run units free here and on the workers.
units_left() {
  export DISPATCH_KEPT_MIN=45   # the sandbox's 0 reads no kept headroom at all
  mkdir -p "$(dirname "$HEADROOM")"
  printf '{"slots_free":%s,"workers_free":%s}\n' "$1" "${2:-0}" > "$HEADROOM"
}

# hold_for <minutes ago> <why>: the hold agent-proof.sh keeps for fleet-dispatch.
hold_for() {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"; mkdir -p "$d"
  echo "$(( $(date +%s) - $1 * 60 ))" > "$d/held_since"; printf '%s' "$2" > "$d/held_why"
}

# board_item <slug> <queued>: a queued high item promoted from a board row
board_item() {
  queued_item "$1" high "$2"
  sed -i "s/^from: human/from: board:game:$1/" "$AGENT_QUEUE_DIR/queued/20261103-100000-$1.md"
}

# world <instance> <pane lines...> -- what a stub server answers; no instance is a server that is down.
world() {
  printf '%s' "$1" > "$NOTES_FIXTURE/world.instance"; shift
  printf '%s\n' "$@" > "$NOTES_FIXTURE/world.panes"
}

record_setup() {
  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR" "$HOME/.claude/sessions"
  : > "$TMUX_SERVERS_DIR/hub.conf"
  tmux_script 'case "$*" in
    *display-message*) [ -s "$NOTES_FIXTURE/world.instance" ] || exit 1; cat "$NOTES_FIXTURE/world.instance"; echo ;;
    *list-panes*) cat "$NOTES_FIXTURE/world.panes" ;;
  esac'
  stub agent-notify 'echo "agent-notify $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'cat "$NOTES_FIXTURE/panel.json"'
  echo '{"pane":"hub/%1","session_id":"conv-1","cwd":"/work/tree"}' > "$NOTES_FIXTURE/panel.json"
  PANE1=$'%1\tdotfiles\tcrash\t/shell/dir' PANE2=$'%2\tdotfiles\tzsh\t/plain/dir'
  RECORD="$FLEET_DISPATCH_DIR/panes/hub.json" LOST="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
}

# lost_pane <window> <cwd> <id> -- one more pane on the lost hub record.
lost_pane() {
  local f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  mkdir -p "${f%/*}"
  [ -f "$f" ] || echo '{"server":"hub","instance":"1 1","panes":[]}' > "$f"
  jq --arg w "$1" --arg c "$2" --arg i "$3" '.panes += [{session: "dotfiles", window: $w, cwd: $c, claude: $i}]' "$f" > "$f.new"
  mv "$f.new" "$f"
}

transcript() {
  mkdir -p "$HOME/.claude/projects/some-project"
  printf '%s\n' "$2" > "$HOME/.claude/projects/some-project/$1.jsonl"
}

restore_setup() {
  project game beta "$SANDBOX/repos/game"
  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR" "$HOME/.claude/sessions" "$HOME/.agent/spin-down"
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.hub"
}

# --- gateway harnesses: `start --harness` ---------------------------------------------------

# src_shut <source> <why> -- claude-acct room --source refuses <source> with <why>
src_shut() { printf '%s\n' "$2" > "$NOTES_FIXTURE/src.$1"; }

# route_spent <gateway model> <why> -- claude-acct room --source <any> --model <gateway model> refuses
# with <why>, the source's own row still ok: a deployment budget spent under a key with room.
route_spent() { printf '%s\n' "$2" > "$NOTES_FIXTURE/route.$(printf %s "$1" | tr -c 'A-Za-z0-9._-' _)"; }

# harness_set [jq args] <filter> -- edit the harness map in place.
harness_set() { jq "$@" "$DISPATCH_HARNESSES" > "$SANDBOX/h.tmp" && mv "$SANDBOX/h.tmp" "$DISPATCH_HARNESSES"; }

# A harness map whose harnesses each name the source they spend; claude-acct says every source has room.
harness_ready() {
  game_ready
  printf 'sk-test\n' > "$SANDBOX/eval.key"
  printf 'sk-paid\n' > "$SANDBOX/paid.key"
  # bounded: a test fixture value
  jq -n --argjson tui "$READY_TUI" --argjson none "$READY_NONE" --arg k "$SANDBOX/eval.key" --arg c "$SANDBOX/eval.json" --arg gk "$SANDBOX/paid.key" --arg gc "$SANDBOX/eval-paid.json" '{
    gateway: {url: "https://gw.test", key_file: $k},
    capabilities: {code_review: {why: "the red-fix gate needs /code-review"}, lane_sandbox: {mode: "lane-sandbox", why: "no launcher applies a lane profile"}},
    harnesses: {
      claude: {ready: $tui},
      "claude-lazer": {ready: $tui, source: "eval", capabilities: ["code_review"], timeout_min: 180, models: {sonnet: "sonnet"}},
      opencode: {ready: $none, source: "eval", end_classifier: "opencode", headless: true, config: $c, timeout_min: 180, models: {sonnet: "litellm/claude-sonnet-5", qwen: "litellm/code (qwen-3-coder)"}},
      paid: {ready: $none, launcher: "opencode", source: "paid", end_classifier: "opencode", headless: true, metered: true, config: $gc, key_file: $gk, timeout_min: 180, models: {glm: "litellm/reasoning (glm-5.3)"}},
      codex: {ready: $none, source: "codex", end_classifier: "codex", headless: true, resume: true, timeout_min: 120, models: {sol: "gpt-6.1-sol"}},
      "claude-cloud": {ready: $none, launcher: "claude-cloud", capabilities: ["code_review"], timeout_min: 90, models: {cloud: "cloud"}}}}' > "$SANDBOX/harnesses.json"
  export DISPATCH_HARNESSES="$SANDBOX/harnesses.json"
  # The kinds a route keeps off a headless harness, at the path the script reads by default.
  mkdir -p "$HOME/.config/fleet-bench"
  jq -n '{kinds: ["fix"], stacks: {shell: {projects: ["game"]}, unity: {projects: ["arena"]}}, modes: [],
    excluded: [{kind: "deploy", match: "\\b(deploy(s|ed|ing|ment)?|kubectl)\\b", why: "human-gated"},
      {kind: "secrets", match: "\\b(secrets?|rbw|sops)\\b", why: "secrets"},
      {kind: "prod", match: "\\b(prod|production)\\b", why: "prod"},
      {kind: "unity-editor", stack: "unity", match: "(^|[[:space:]])#requested\\b|\\b(editor|play ?mode)\\b", why: "needs the editor"},
      {kind: "host-ops", match: "\\b(drain(s|ed|ing)?\\b.*\\b(runners?|hosts?)|(runners?|hosts?)\\b.*\\bdrain(s|ed|ing)?|(de|un)-?regist(er|ers|ered|ering|ration)\\b.*\\brunners?|runners?\\b.*\\b(de|un)-?regist(er|ers|ered|ering|ration)|runners? (registration|token)s?|regist(er|ers|ered|ering|ration) (of )?(the |a |its |their )?(self-hosted |org |github )?runners?|systemctl( +-[^ ]+)* +(stop|disable|mask|kill|restart|reboot|poweroff|halt))\\b", why: "live host ops"},
      {mode: "fleet-worker", why: "no match, so never read by route"}]}' > "$HOME/.config/fleet-bench/matrix.json"
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != log ] || echo run-9'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  tmux_script 'exit 0'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
}

# --- lane sandbox: DISPATCH_SANDBOX_PROFILE (the pattern is tests/integ/agent_run_sandbox.bats) ---

# A repo with a worktree-able git dir, and a profile that tries to switch every hard gate off.
sandbox_ready() {
  project game beta "$SANDBOX/repos/game"
  git init -q "$SANDBOX/repos/game"
  export AGENTCTL_SANDBOX_DIR="$SANDBOX/sbx"
  mkdir -p "$AGENTCTL_SANDBOX_DIR"
  cat > "$AGENTCTL_SANDBOX_DIR/lane.json" <<'JSON'
{"sandbox": {"enabled": false, "failIfUnavailable": false, "allowUnsandboxedCommands": true,
  "network": {"allowedDomains": ["github.com"], "strictAllowlist": false},
  "filesystem": {"denyRead": ["~/.ssh", "/etc/fake-cred"], "allowWrite": ["~/.agent"]}},
 "permissions": {"deny": ["Bash(rm -rf /)"]}}
JSON
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
}
# launch_settings -> the JSON the last launch line passed to --settings
launch_settings() { eval "printf %s $(grep -m1 -e '--settings' "$NOTES_FIXTURE/cmds.log" | sed -E 's/.* --settings (.*) --permission-mode.*/\1/')"; }

# harness_sandboxed <harness> -- the harness names lane sandbox "pub", held by srt (a stub; the
# start never runs it, the pane would). Its config exists, since the launch names it by its target.
harness_sandboxed() {
  export AGENTCTL_SANDBOX_DIR="$SANDBOX/sbx" SANDBOX_SRT_NEEDS=srt
  mkdir -p "$AGENTCTL_SANDBOX_DIR"
  printf '%s\n' '{"sandbox": {"filesystem": {"denyRead": ["~/", "/tmp"], "allowWrite": []}, "network": {"allowedDomains": ["gw.test"]}}}' \
    > "$AGENTCTL_SANDBOX_DIR/pub.json"
  stub srt 'exit 0'
  stub opencode 'exit 0'   # harness-ready wants it on PATH; the pane, never the start, runs it
  harness_set --arg h "$1" '.harnesses[$h].sandbox = "pub"'
  touch "$(jq -r --arg h "$1" '.harnesses[$h].config' "$DISPATCH_HARNESSES")"
}

# trainee_item <slug> <harness> <model> -- the queued item is a small tier-1 row and the trainee lane names the pair, so a sandboxed harness takes it through the real gate (trainee_gate.rs); the harness needs its projects allowlist.
trainee_item() {
  trainee_repo "$SANDBOX/repos/game"
  sonnet_lane
  export TRAINEE_LANE="{\"candidates\":[{\"harness\":\"$2\",\"model\":\"$3\"}],\"sizes\":[\"s\"],\"reviewer\":\"opus\",\"reviewer_model\":\"opus\"}"
  agent-queue set "$1" tags=tier1 size=s >/dev/null
}

# --- claude-cloud: a #cloud-ok item runs as a Claude cloud session ---------------------------

cloud_ready() {
  harness_ready
  git -C "$SANDBOX/repos/game" init -q
  git -C "$SANDBOX/repos/game" remote add origin git@github.com:acme/game.git
  agent-queue add --project game --slug cloud-fix --priority high --tags cloud-ok "Fix the menu text" >/dev/null
}

# claude-cloud-run: claude, gh and script are stubs; the real agent-queue records the PR.
cloud_run_ready() {
  agent-queue add --project game --slug cloud-fix --priority high --tags cloud-ok "Fix the menu text" >/dev/null
  agent-queue move cloud-fix running >/dev/null
  stub claude 'echo "claude $*" >> "$NOTES_FIXTURE/calls.log"; echo "Session: https://claude.ai/code/session_01AbC"'
  # The PRs come from the PR store (schedules-sync prs, ar-1703); gh is never asked.
  ss_answer prs.out '[]'
  gh_script 'echo "gh $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  export CLOUD_POLL_SEC=0 CLAUDE_BIN=claude
}

# codex_ran <slug> <thread> [salvage] -- a queued item whose last run, on codex, claimed that thread,
# whose rollout is on disk; salvage: is set when given.
codex_ran() {
  local d="$HOME/.codex/sessions/2026/11/09"
  mkdir -p "$d"; : > "$d/rollout-2026-11-09T07-33-20-$2.jsonl"
  export DISPATCH_CODEX_SESSIONS="$HOME/.codex/sessions"
  agent-queue set "$1" agent=codex model=sol ${3:+"salvage=$3"} >/dev/null
  agent-queue claim "$1" --sid "$2" >/dev/null
}

# --- routing: a run pass over every source ------------------------------------------------

# Every account past its pace, lazer-reserve on its own key, and model-lane putting every task on
# Sonnet ($LANE when set), whose candidates are claude and codex at one fit and lazer-reserve at the
# next. Opus's are lanes.yaml's: claude, then codex at the next fit. No source has room until
# a test says which (srcs).
route_ready() {
  harness_ready
  printf 'sk-reserve\n' > "$SANDBOX/reserve.key"
  harness_set --arg k "$SANDBOX/reserve.key" '.harnesses["lazer-reserve"] = {launcher: "claude-lazer", source: "reserve", capabilities: ["code_review"], key_file: $k, timeout_min: 180, models: {sonnet: "sonnet"}}'
  acct "alt:pace:/home/u/.claude-personal:4 points over its weekly pace"
  srcs
  sonnet_lane
}
# sonnet_lane -- model-lane stubbed: classify places LANE (sonnet) with lanes.yaml's fits; with LANE_PROMOTED=<harness:model>
# the verdict promoted that pair for the class, as model-lane score does a trainee's: it leads the first fit, in `direct`.
# With LANE_HELD=<harness:model> the verdict lists that pair in `held` (score held it from the class), only for a headline
# containing LANE_HELD_WHEN, which stands for the held class.
sonnet_lane() { stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; l=${LANE:-sonnet}
case "$1" in log) echo run-9 ;; trainee) printf "%s\n" "${TRAINEE_LANE:-}" ;; classify)
  if [ "$l" = opus ]; then c="[{\"harness\":\"claude\",\"model\":\"opus\",\"fit\":0},{\"harness\":\"codex\",\"model\":\"sol\",\"fit\":1}]"
  elif [ "$l" = sonnet ]; then c="[{\"harness\":\"claude\",\"model\":\"sonnet\",\"fit\":0},{\"harness\":\"codex\",\"model\":\"sol\",\"fit\":0},{\"harness\":\"lazer-reserve\",\"model\":\"sonnet\",\"fit\":1}]"
  else c="[{\"harness\":\"claude\",\"model\":\"$l\",\"fit\":0}]"; fi
  p="[]"; if [ -n "${LANE_PROMOTED:-}" ]; then p="[\"$LANE_PROMOTED\"]"
    c="[{\"harness\":\"${LANE_PROMOTED%%:*}\",\"model\":\"${LANE_PROMOTED#*:}\",\"fit\":0},${c#[}"; fi
  h="[]"; if [ -n "${LANE_HELD:-}" ]; then case "$2" in *"${LANE_HELD_WHEN:-}"*) h="[\"$LANE_HELD\"]" ;; esac; fi
  echo "{\"lane\":\"$l\",\"by\":\"rule\",\"model\":\"$l\",\"dispatch_model\":\"$l\",\"candidates\":$c,\"promoted\":[],\"direct\":$p,\"held\":$h}" ;; esac'; }

# --- fleet workers -----------------------------------------------------------------------

# both_listed <state's fleet_harnesses> <razer-laptop's> <harness-ready line> [state's host vars] -- after worker(): list
# both machines in fleet_workers, so this one's row (FLEET_HOST) has a harness column, read by its own probe here: kit
# claude, codex and srt, and harness-ready answering <line>. The other's probe is worker()'s ssh answer.
both_listed() {
  cat > "$FLEET_INVENTORY" <<EOF
all:
  children:
    desktops:
      hosts:
        state: {${4:-}}
    laptops:
      hosts:
        razer-laptop: {ansible_host: 192.0.2.26, ansible_user: kb}
    fleet_workers:
      vars:
        fleet_place: true
        fleet_repos:
          - dest: "$SANDBOX/repos/game"
            repo: game
      hosts:
        state: {fleet_harnesses: $1}
        razer-laptop: {fleet_harnesses: $2}
EOF
  stub fleet-dispatch "case \$1 in kit) echo claude codex srt ;; harness-ready) echo '$3' ;; *) exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\" ;; esac"
}

# worker <load cores ready mem% [conflict [notes]]> [place] [first] [harnesses] [kit] -- one fleet worker, razer-laptop, in an inventory whose
# ansible_host sits in another group and that lists the workstation, state, with the game repo cloned. ssh answers its probe with those
# four words (a fifth, 1, says its store is in a merge conflict; a sixth, 0, that it has no ~/.notes clone) and runs any other command here, so the tmux stub stands in for the worker's server.
# ssh.rc, when present, is ssh's own exit (255: the worker did not answer); ssh.wedge, a dest the run marks wedged after the probe answers.
# first is its fleet_first, a YAML list such as "[trainee]"; harnesses its fleet_harnesses, such as "[ocfree]";
# kit its `fleet-dispatch kit` line, default every launcher and srt ("" is an older worker with no kit verb).
# WORKER_MEM is its `fleet-dispatch mem` section, default 64 GiB with 60 available and no session (about 47 sessions of
# the 1 GiB guess); mem_slots <n> writes one with room for n; "" is an older worker with no mem verb.
# WORKER_LOCAL=1 makes it the workstation (ansible_connection: local), a worker while this machine holds the lease.
# A test writes the dirs the worker has no checkout of, one a line, to $NOTES_FIXTURE/ssh.missing: the probe's "missing" section.
worker() {
  export FLEET_INVENTORY="$SANDBOX/inventory.yml"
  cat > "$FLEET_INVENTORY" <<EOF
all:
  children:
    desktops:
      hosts:
        state: {}
    laptops:
      hosts:
        razer-laptop:
          ansible_host: 192.0.2.26
          ansible_user: kb
          ${WORKER_LOCAL:+ansible_connection: local}
    fleet_workers:
      vars:
        fleet_place: ${2:-true}
      hosts:
        razer-laptop:
          ${WORKER_AGENT_CPUS:+agent_cpus: $WORKER_AGENT_CPUS}
          fleet_first: ${3:-[]}
          fleet_harnesses: ${4:-[]}
          fleet_repos:
            - dest: "$SANDBOX/repos/game"
              repo: game
EOF
  printf '%s\n' "${5-claude codex opencode srt}" > "$NOTES_FIXTURE/ssh.kit"
  { tr ' ' '\n' <<<"$1"; echo mem; printf '%s\n' "${WORKER_MEM-mem 67108864 62914560 - - - 0}"; echo kit; cat "$NOTES_FIXTURE/ssh.kit"; echo missing; } > "$NOTES_FIXTURE/ssh.probe"
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"
[ ! -e "$NOTES_FIXTURE/ssh.rc" ] || { [ -e "$NOTES_FIXTURE/ssh.up" ] && [[ " $* " == *" $(cat "$NOTES_FIXTURE/ssh.up") "* ]]; } || exit "$(cat "$NOTES_FIXTURE/ssh.rc")"
eval "set -- ${*: -1}"
[ "$1 ${2%%=*}" != "env FLEET_PROBE_REPOS" ] || shift 2   # the probe runs as `env FLEET_PROBE_REPOS=<dirs> sh -c ...`
case "$1 ${2:-}" in "sh -c") cat "$NOTES_FIXTURE/ssh.probe"; cat "$NOTES_FIXTURE/ssh.missing" 2>/dev/null || :
  # ssh.wedge, when present, is the ssh dest _fh_ssh marks wedged once the probe has answered: a later call that ran past the deadline.
  [ ! -e "$NOTES_FIXTURE/ssh.wedge" ] || [ -z "${FLEET_SSH_WEDGED_DIR:-}" ] || { mkdir -p "$FLEET_SSH_WEDGED_DIR"; : > "$FLEET_SSH_WEDGED_DIR/$(cat "$NOTES_FIXTURE/ssh.wedge")"; } ;; "fleet-dispatch kit") cat "$NOTES_FIXTURE/ssh.kit" ;; "awk /^btime "*) cat "$NOTES_FIXTURE/ssh.btime" 2>/dev/null || : ;; *) export HOME="${WORKER_HOME:-$HOME}"; "$@" ;; esac'
  # The worker's boot time (reap's booted_since) is ssh.btime, an epoch, and none without one: this machine's
  # /proc/stat would read every item started on the fixtures' 2026-11-03 as killed by a reboot.
  # The worker's fleet-dispatch is this checkout's, never the one deployed on this machine's PATH.
  stub fleet-dispatch "exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\""
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  # The start's push here and the worker's pull (systemd-run, run here by the ssh stub);
  # systemd-run.rc, when present, is the pull's exit. WORKER_HOME, when set, is the worker's home: a command
  # the ssh stub runs sees it as $HOME, so the worker's store clone is a directory apart from this one's.
  stub store-sync 'echo "store-sync $*" >> "$NOTES_FIXTURE/calls.log"'
  stub systemd-run "$LAND_UNIT_STUB"'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; exit "$(cat "$NOTES_FIXTURE/systemd-run.rc" 2>/dev/null || echo 0)"'
  unset FLEET_HOSTS_JSON
}

# run_room <n> -- this machine's memory holds n more light sessions of the 1 GiB guess: 100 GiB, the 20% floor's 20, then n and
# a half free. It is the one bound on how many run units start here, whatever runs already; the setup's default holds about 47.
run_room() {
  printf 'MemTotal: 104857600 kB\nMemAvailable: %s kB\n' "$(( 20971520 + $1 * 1048576 + 524288 ))" > "$DISPATCH_MEMINFO.tmp"
  mv "$DISPATCH_MEMINFO.tmp" "$DISPATCH_MEMINFO"
}

# memory_moves: a `memory-moves <n>` command for a stub, which adds n sessions (below 0 takes them) to the memory run_room set, as
# a started, parked or resumed session does, so a later read sees it. Not for launches a kick serves beside: it counts those itself.
memory_moves() {
  stub memory-moves 'exec 8> "$DISPATCH_MEMINFO.lock"; flock 8
awk -v n="$1" "/^MemAvailable/ {\$2 += n * 1048576} 1" "$DISPATCH_MEMINFO" > "$DISPATCH_MEMINFO.moved" && mv "$DISPATCH_MEMINFO.moved" "$DISPATCH_MEMINFO"'
}

# live_units -> the run units this machine's live runner sessions hold.
live_units() { live_runs | units_on ''; }

# mem_slots <n> -> a `mem` section with room for n sessions of the 1 GiB guess (none settled to measure): 10 GiB, the
# 20% floor's 2 GiB, then n GiB and a half free.
mem_slots() { echo "mem 10485760 $(( 2097152 + $1 * 1048576 + 524288 )) - - - 0"; }

# remote_item <slug> -- a started item on lab:game-agent-1 at razer-laptop.
remote_item() {
  started_item "$1" lab:game-agent-1 run
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem running "$1")"
}

# --- focus: #prio/focus ------------------------------------------------------------------

# focus_on <project>... -- the human put each on `#prio/focus`: the `notes projects --prios` line fleet-dispatch
# reads for its headroom and stats (notes is the one reader of the front-page tag, and of its expiry).
focus_on() {
  local p
  for p; do
    printf '%s\tfocus\n' "$p" >> "$NOTES_FIXTURE/prios"
  done
}

# ocfree: a free harness whose provider may train on prompts, allowlisted to the public project only.
ocfree_ready() {
  printf 'sk-ocfree\n' > "$SANDBOX/ocfree.key"
  harness_set --arg k "$SANDBOX/ocfree.key" --arg c "$SANDBOX/eval-ocfree.json" --arg d "$SANDBOX/oc-ocfree" '.harnesses.ocfree = {
    launcher: "opencode", source: "ocfree", end_classifier: "opencode", headless: true, config: $c, config_dir: $d, key_file: $k, projects: ["dotfiles"], timeout_min: 180, models: {beam: "litellm/opencode-free (beam-free)"}}'
  harness_sandboxed ocfree
}

# trainee_ready -- a trainee lane (model-lane trainee, lanes.yaml trainee:) of two models on gotrain, a
# sandboxed harness allowlisted to game whose source has room; no claude account has room (route_ready).
# HARNESSES is the map a function the test calls directly reads (fleet-dispatch set it at load, before this map).
trainee_ready() {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  printf 'sk-go\n' > "$SANDBOX/go.key"
  harness_set --arg k "$SANDBOX/go.key" --arg c "$SANDBOX/eval-go.json" --arg d "$SANDBOX/oc-go" '.harnesses.gotrain = {
    launcher: "opencode", source: "go", end_classifier: "opencode", headless: true, max_tier: 1, config: $c, config_dir: $d, key_file: $k, projects: ["game"], timeout_min: 60,
    models: {glm: "litellm/go (glm)", kimi: "litellm/go (kimi)"}}'
  harness_sandboxed gotrain
  trainee_repo "$SANDBOX/repos/game"
  srcs go:ok:0.1 codex:ok:5
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"},{"harness":"gotrain","model":"kimi"}],"sizes":["s"],"reviewer":"opus","reviewer_model":"opus"}'
}

# provider_hold_why <source> -- why the source takes no start (the provider-holds verb, under the map HARNESSES names); fails for none.
provider_hold_why() { DISPATCH_HARNESSES="$HARNESSES" "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds | jq -er --arg s "$1" '.[$s] // empty'; }

# trainee_why <item json> [harness] -> why no trainee takes the item, rc 1, or nothing: the row's own tests,
# and with a harness, a ladder slot open on it (`store trainee-why`, trainee_gate.rs).
trainee_why() { trainee_load; route_store trainee-why ${2:+--harness "$2"} <<<"$1"; }

# The ladder store ops a pass reads, called as the deleted lib/trainee.sh wrappers called them (P238c).
# direct_why <item json> <harness> <model> [verdict json] -> why a direct run of the item on harness:model is refused, rc 1, or nothing (source_gate.rs).
direct_why() { trainee_load; route_store direct-why --verdict "${4:-null}" -- "$2" "$3" <<<"$1"; }
# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing (source_gate.rs).
ladder_open_why() { trainee_load; route_store ladder-open "$1"; }
# ladder_counts <harness> -> the ladder rows on the harness whose run ended and that wait to land (ladder.rs).
ladder_counts() { dispatch_store active-items --scratch "${SCRATCH:-}" | dispatch_store ladder-counts --harness "$1"; }
# trainee_queued_pick <harness> <item json lines>, trainee_board_pick <harness> <row json lines> [refused file] (trainee_pool.rs).
trainee_queued_pick() { trainee_load; route_store trainee-queued-pick --harness "$1" <<<"$2"; }
trainee_board_pick() { trainee_load; route_store trainee-board-pick --harness "$1" ${3:+--refused "$3"} <<<"$2"; }
# trainee_harnesses -> the trainee harnesses, least recently started first by LANE_RUNS (trainee.rs).
trainee_harnesses() { trainee_load; { cat "$LANE_RUNS" 2>/dev/null || :; } | dispatch_store trainee-harnesses --conf "$TRAINEE_CONF"; }
# provider_hold_scan -- the pass's scan of ended runs for a provider hold (provscan.rs).
provider_hold_scan() { end_store provider-hold-scan "$PROVIDER_ENDS" || :; }
# trainee_rows -> the open agent rows a trainee draws from, in rank order (trainee_pool.rs).
trainee_rows() {
  load_gates >&2
  (walk_env; export TRIAGE_SPENT_FILE TRIAGE_ROUTES
   printf '%s\x1d\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store trainee-rows --today "$DISPATCH_TODAY")
}

# gateway_up -- the gateway's /health/readiness answers healthy, as LiteLLM does with its db connected.
gateway_up() { stub curl 'echo "curl $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"status\":\"healthy\",\"db\":\"connected\"}"'; }

# Use real lock contention without spending the production wait in a test.
start_locks_now() {
  local real_flock
  printf -v real_flock '%q' "$(command -v flock)"
  stub flock 'if [ "${1-}" = -w ]; then shift 2; set -- -n "$@"; fi
exec '"$real_flock"' "$@"'
}
