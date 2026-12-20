# shellcheck shell=bash
# fleet-dispatch lib/hosts.sh: Fleet worker probing and placement, and the verbs a worker answers for the dispatcher (hosts, harness-ready, kit, harness-prep).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ready_probe_why <ready_probe json> [harness] -> why that profile probe fails here, rc 1, or nothing: each tool on PATH,
# then the probe command, bounded by its timeout (it runs inside every pass's ssh probe, and a login check that hangs
# would stall it), then, given the harness, the probe's `models` check (probe_models_why). The messages are the
# profile's own; `{rc}` in `failed` is the command's exit code.
ready_probe_why() {
  local p="$1" t rc=0 cmd
  while read -r t; do
    command -v "$t" >/dev/null 2>&1 || { jq -r .tools_missing <<<"$p"; return 1; }
  done < <(jq -r '.tools[]' <<<"$p")
  mapfile -t cmd < <(jq -r '.cmd[]' <<<"$p")
  timeout "$(jq -r .timeout <<<"$p")" "${cmd[@]}" >/dev/null 2>&1 || rc=$?
  [ "$rc" -ne 124 ] || { jq -r .no_answer <<<"$p"; return 1; }
  [ "$rc" -eq 0 ] || { jq -r --arg rc "$rc" '.failed | gsub("\\{rc\\}"; $rc)' <<<"$p"; return 1; }
  [ -n "${2:-}" ] && [ "$(jq -r '.models // null | type' <<<"$p")" = object ] || return 0
  probe_models_why "$p" "$2"
}

# probe_models_why <probe json> <harness> -> the probe's `models.unknown` message, rc 1, when its `models.cmd`
# (bounded by the probe's timeout) lists no line for a model id the harness maps (harnesses.json `models`), or
# nothing. A list that matches none of them says so with what the command printed, since that is more often a
# sign-in prompt or a failed fetch than every model retired. Both sides are compared in one form (lowercased, each
# run of other characters a dash), since agy lists "Gemini 4 Carbon (Medium)" for the id gemini-4-carbon-medium; an
# id matches a line holding it between dashes or ends. A retired model then reads as one refused start with its
# name, not a run per pass that agy refuses (ar-7425).
probe_models_why() {
  local p="$1" h="$2" cmd out rc=0 missing
  mapfile -t cmd < <(jq -r '.models.cmd[]' <<<"$p")
  out=$(timeout "$(jq -r .timeout <<<"$p")" "${cmd[@]}" 2>&1) || rc=$?
  [ "$rc" -ne 124 ] || { echo "${cmd[*]} did not answer in $(jq -r .timeout <<<"$p")s"; return 1; }
  [ "$rc" -eq 0 ] || { echo "${cmd[*]} failed here (rc $rc): $(head -c 200 <<<"$out")"; return 1; }
  missing=$(jq -r --arg h "$h" --arg out "$out" '
    def norm: ascii_downcase | gsub("[^a-z0-9]+"; "-") | ltrimstr("-") | rtrimstr("-");
    [$out | split("\n")[] | norm | select(. != "")] as $listed
    | [.harnesses[$h].models // {} | to_entries[] | .value | tostring] as $ids
    | [$ids[] | . as $id | norm as $n | select([$listed[] | ("-" + . + "-") | contains("-" + $n + "-")] | any | not) | $id] | unique
    | if length == 0 then empty elif length == ($ids | unique | length) then "NONE:" + join(", ") else join(", ") end' "$HARNESSES" 2>&1) ||
    { echo "$HARNESSES: the model table for $h cannot be read: $missing"; return 1; }
  [ "${missing#NONE:}" = "$missing" ] ||
    { echo "${cmd[*]} lists none of the models $h maps (${missing#NONE:}): its list is empty or unreadable, or all of them are retired; it printed: $(head -c 200 <<<"$out" | tr '\n' ' ')"; return 1; }
  [ -z "$missing" ] || { jq -r --arg m "$missing" --arg h "$h" '.models.unknown | gsub("\\{models\\}"; $m) | gsub("\\{harness\\}"; $h)' <<<"$p"; return 1; }
}

# harness_ready_why <harness> -> why this machine cannot run it as a fleet worker does, rc 1, or nothing.
# A worker runs a harness whose run type has a ready_probe (codex on its own ChatGPT login; agy on its own Google
# login, inside a lane sandbox), and a sandboxed opencode harness (headless, its own config_dir): those need the
# map entry, the launcher, the lane sandbox's profile and an srt that starts under it
# (sandbox_srt_start_refusal); opencode also its config and key file. The probe's tools, command and messages
# are the run type's (run-types.json); a probe with `sandboxed: false` stands alone. The map, the configs and the
# profiles come with the private overlay; the key files and srt with home-config's fleet-worker role; the
# codex and agy logins are the human's (`codex login`, `agy` there).
harness_ready_why() {
  local h="$1" l sbx cfg key prof why probe
  [ -r "$HARNESSES" ] || { echo "no harness map at $HARNESSES"; return 1; }
  jq -e --arg h "$h" '.harnesses | has($h)' "$HARNESSES" >/dev/null 2>&1 || { echo "$HARNESSES has no $h"; return 1; }
  l=$(harness_launcher "$h")
  probe=$(run_type_ready_probe "$(harness_profiled "$h" || echo "$h")")
  if [ -n "$probe" ] && [ "$(jq -r .sandboxed <<<"$probe")" = false ]; then ready_probe_why "$probe" "$h"; return; fi
  [ -n "$probe" ] || run_types_ok || { echo "$DISPATCH_RUN_TYPES fails its check, so no run type's ready probe can be read"; return 1; }
  [ -n "$probe" ] || { [ "$l" = opencode ] && [ -n "$(jq -r --arg h "$h" '.harnesses[$h].config_dir // empty' "$HARNESSES")" ]; } ||
    { echo "it is neither codex, agy nor an opencode harness with a config_dir, and a worker runs only those"; return 1; }
  sbx=$(harness_sandbox "$h"); [ -n "$sbx" ] || { echo "it names no lane sandbox, and a worker runs only a sandboxed harness"; return 1; }
  command -v "$l" >/dev/null 2>&1 || { echo "$l is not on PATH"; return 1; }
  prof="$SANDBOX_DIR/$sbx.json"
  jq -e "$SANDBOX_SHAPE" "$prof" >/dev/null 2>&1 || { echo "its lane sandbox $prof is missing or not a valid profile"; return 1; }
  why=$(sandbox_srt_start_refusal "$prof"); [ -z "$why" ] || { echo "lane sandbox '$sbx' cannot hold $h: $why"; return 1; }
  if [ -n "$probe" ]; then ready_probe_why "$probe" "$h"; return; fi
  cfg=$(jq -r --arg h "$h" '.harnesses[$h].config // "" | sub("^~"; env.HOME)' "$HARNESSES")
  [ -n "$cfg" ] && [ -r "$cfg" ] || { echo "its config ${cfg:-(none in the map)} is not readable"; return 1; }
  key=$(dispatch_store harness-key-file --harnesses "$HARNESSES" -- "$h"); [ -r "$key" ] || { echo "its key file $key is not readable"; return 1; }
}

# cmd_harness_ready <harness>... -- one line each: the name when this machine runs it (harness_ready_why),
# else "<name>: <why>". probe_hosts runs it on each worker that lists fleet_harnesses; an older
# fleet-dispatch there prints nothing on stdout, so none of them reads ready. The harnesses are checked at once
# and said in the order given: in turn, six took 10.9 s of a kick's first probe (agy's ready probe about 4 s, ar-8066).
cmd_harness_ready() { fan_out 0 harness_ready_line -- "$@"; }

# harness_ready_line <harness> -- cmd_harness_ready's line for it.
harness_ready_line() {
  local why
  if why=$(harness_ready_why "$1"); then echo "$1"; else echo "$1: $why"; fi
}

# cmd_kit -- one line, space-separated: each launcher this machine runs a fleet session on (claude when
# it is on PATH and fleet-node finds every Claude account signed in, codex, opencode, agy), and srt when
# srt can hold a run here (sandbox_srt_refusal). probe_hosts and start --host ask it on each worker, so
# a worker takes an item on the harness it has, and a sandboxed start only where srt is.
cmd_kit() {
  local t kit=()
  command -v claude >/dev/null 2>&1 && "$HERE/fleet-node" ready claude >/dev/null 2>&1 && kit+=(claude)
  for t in codex opencode agy; do command -v "$t" >/dev/null 2>&1 && kit+=("$t"); done
  [ -n "$(sandbox_srt_refusal)" ] || kit+=(srt)
  ! workflow_scope_held || kit+=(ghwf)
  echo "${kit[*]}"
}

# workflow_scope_held -- whether this machine's gh token holds the `workflow` scope (X-OAuth-Scopes of
# `gh api -i user`), which a push of a branch that changes .github/workflows needs. A token that sends no
# scope list (fine-grained, app) reads as none. One gh call is spent a DISPATCH_WORKFLOW_SCOPE_TTL_S, on the
# human's REST budget (api-clients.md): the answer is kept in WORKFLOW_SCOPE_FILE as "<epoch> yes|no", and a
# gh call that fails or outlasts DISPATCH_WORKFLOW_SCOPE_GH_S (no network, a spent budget) keeps the last one, or
# none, and is tried again after DISPATCH_WORKFLOW_SCOPE_RETRY_S. Deleting the file re-reads it on the next call.
workflow_scope_held() {
  local f=${WORKFLOW_SCOPE_FILE:-${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}/gh-workflow-scope} at='' held='' out scopes
  { read -r at held <"$f"; } 2>/dev/null || :
  if [[ "$at" =~ ^[0-9]+$ ]] && [ $(( $EPOCHSECONDS - at )) -lt "$DISPATCH_WORKFLOW_SCOPE_TTL_S" ]; then [ "$held" = yes ]; return; fi
  if out=$(timeout "$DISPATCH_WORKFLOW_SCOPE_GH_S" gh api -i user 2>/dev/null); then
    scopes=$(tr -d '\r' <<<"$out" | grep -i -m1 '^x-oauth-scopes:' | cut -d: -f2- | tr -d ' ') || scopes=''
    [[ ",$scopes," == *,workflow,* ]] && held=yes || held=no
    at=$EPOCHSECONDS
  else at=$(( $EPOCHSECONDS - DISPATCH_WORKFLOW_SCOPE_TTL_S + DISPATCH_WORKFLOW_SCOPE_RETRY_S ))   # a failed call is tried again in RETRY_S, not every call
  fi
  { mkdir -p "$(dirname "$f")" && echo "$at ${held:-no}" >"$f"; } 2>/dev/null || :
  [ "$held" = yes ]
}

# cg_kb <cgroup dir> -> its non-reclaimable memory in kB: memory.current less its file LRU and reclaimable slab,
# the part MemAvailable does not count as free. With a second argument "ws" the active file LRU stays charged (the
# working set: the node and claude binaries a full slice re-reads, so evicting it is the thrash, not room), and only the
# inactive file LRU and reclaimable slab come off. Fails when the cgroup has no memory controller.
cg_kb() {
  local c re='^(active_file|inactive_file|slab_reclaimable)$'
  { read -r c <"$1/memory.current"; } 2>/dev/null && [[ "$c" =~ ^[0-9]+$ ]] || return 1
  [ "${2:-}" = ws ] && re='^(inactive_file|slab_reclaimable)$'
  awk -v c="$c" -v re="$re" '$1 ~ re { f += $2 } END { r = c - f; print int((r < 0 ? 0 : r) / 1024) }' "$1/memory.stat"
}

# cmd_mem -- this machine's memory as a start reads it (mem_room): one line "mem <MemTotal kB> <MemAvailable kB>
# <pods kB|-> <slice max kB|-> <slice kB|-> <reserve kB> <slice shmem kB|->", then "s <kB> <age s>" for each dispatched session. Every
# kB is a cgroup's non-reclaimable memory (cg_kb). The slice alone keeps its active file working set while a session is
# live (mem_room subtracts it from the limit, so what it leaves is the room; the per-session figures stay marginal,
# the memory a session adds, which is what the room is divided by). pods is the k3s pods' (kubepods.slice, or kubepods under the
# cgroupfs driver), - on a machine that is no node; slice is the login user's slice, whose MemoryMax (home-config
# agent-host-budget, agent_mem) holds every pane and session, - when it has none; in a fleet-agent container, which has
# no user slice, it is the container's own cgroup (its memory.max), not the host's MemAvailable. A session is an agent-*.scope
# under the user manager's app.slice (launch), aged by its cgroup's mtime, which is its start. reserve is what the
# fleet lease's singleton units (fleet-lease units) hold on the machine holding that lease, room kept for each to
# double: sessions filled razer-laptop and agent-web was OOM-killed 20 times on 2026-12-07 (ar-7433); 0 elsewhere.
# shmem is the slice's shared memory (tmpfs files, mostly /tmp), already counted in its kB; - when the slice is unread.
# With no swap it never pages out: razer's leaked /tmp held 11 of its 20 GiB slice while every pass read 0 room (ar-10135).
# DISPATCH_CGROUP and DISPATCH_MEMINFO point it at another tree (tests).
cmd_mem() {
  local cg=${DISPATCH_CGROUP:-/sys/fs/cgroup} u slice app pods=- smax=- sused=- shm=- res=0 now unit path kb
  u=$(id -u); slice=$cg/user.slice/user-$u.slice; app=$slice/user@$u.service/app.slice
  for path in "$cg/kubepods.slice" "$cg/kubepods"; do pods=$(cg_kb "$path") && break; pods=-; done
  # A fleet-agent container has no user.slice: its cgroup namespace root is its own cgroup, so its memory.max is the
  # limit (the host's root cgroup has no memory.max or memory.current, so this reads - there).
  # With a session live the slice is read with its working set charged (cg_kb ws): hp-victus's 9G slice read 6 free
  # sessions with the active file pages netted off, then thrashed to load 175 (ar-8758). With none live no session can
  # be what thrashes it, and idle active cache (a finished build) must not stall dispatch, so it nets off as before.
  local ws=; compgen -G "$app/agent-*.scope" >/dev/null && ws=ws
  sused=$(cg_kb "$slice" $ws) || { slice=$cg; sused=$(cg_kb "$slice" $ws); }
  if [ -n "$sused" ]; then
    smax=$(cat "$slice/memory.max" 2>/dev/null); [[ "$smax" =~ ^[0-9]+$ ]] && smax=$(( smax / 1024 )) || smax=-
    shm=$(awk '$1 == "shmem" { k = int($2 / 1024) } END { print k + 0 }' "$slice/memory.stat" 2>/dev/null) || shm=0
  else sused=-; fi
  if fleet-lease held >/dev/null 2>&1; then
    while IFS= read -r unit; do
      path=$(systemctl --user show -p ControlGroup --value "$unit" 2>/dev/null)
      [ -n "$path" ] && kb=$(cg_kb "$cg$path") && res=$(( res + kb ))
    done < <(fleet-lease units 2>/dev/null)
  fi
  awk -v p="$pods" -v m="$smax" -v s="$sused" -v r="$res" -v h="$shm" '/^MemTotal:/ { t = $2 } /^MemAvailable:/ { a = $2 } END { if (t) print "mem", t, a, p, m, s, r, h }' "${DISPATCH_MEMINFO:-/proc/meminfo}"
  now=$(date +%s)
  for path in "$app"/agent-*.scope; do
    [ -d "$path" ] && kb=$(cg_kb "$path") || continue
    echo "s $kb $(( now - $(stat -c %Y "$path") ))"
  done
}

# host_has <kit> <tool> -- the tool is in that kit (cmd_kit's line).
host_has() { [[ " $1 " == *" $2 "* ]]; }

# host_start_why <host> <item> <harness> -> why start --host cannot open that item on that worker, rc 1;
# nothing, rc 0, when it can. The worker's kit is this pass's probe (HOST_KIT), else asked now (a hand
# start): it needs the harness's launcher, and under DISPATCH_SANDBOX_PROFILE srt too (claude's lane
# sandbox and the sandboxed harnesses are built on it).
host_start_why() {
  local kit l rc=0
  l=$(store_split_why); [ -z "$l" ] || { echo "$1: $l; $2 stays queued"; return 1; }
  # ssh's 255 is a worker that did not answer; any other failure (an older fleet-dispatch, no kit verb) is an empty kit.
  if [ -n "${HOST_KIT[$1]+set}" ]; then kit=${HOST_KIT[$1]}; else kit=$(fleet_host_run "$1" fleet-dispatch kit 2>/dev/null) || { rc=$?; kit=''; }; fi
  [ "$rc" != 255 ] || { echo "$1 did not answer (fleet-dispatch kit there); $2 stays queued"; return 1; }
  l=$(harness_launcher "$3")
  host_has "$kit" "$l" || { echo "$2 would run on $3, and $1 has no $l it can run (fleet-dispatch kit there: ${kit:-nothing}); it stays queued"; return 1; }
  [ -z "$DISPATCH_SANDBOX_PROFILE" ] || host_has "$kit" srt ||
    { echo "$1 has no srt (fleet-dispatch kit there: ${kit:-nothing}), so it cannot hold lane sandbox '$DISPATCH_SANDBOX_PROFILE'; $2 stays queued"; return 1; }
}

# prep_srt <lane sandbox> <cwd> <harness> <out> <settings cmd...> -- write the srt settings the command
# builds under the lane sandbox, loaded from the item's repo, to <out>; rc 1, said, when it cannot be applied.
prep_srt() {
  local sbx="$1" cwd="$2" h="$3" out="$4"; shift 4
  (role_die() { say "$*"; exit "$EX_CONFIG"; }
    cd "$cwd" && SANDBOX_PROFILE=$sbx GH_TOKEN_FILE='' && sandbox_load && "$@" >"$out") ||
    { say "start: lane sandbox '$sbx' cannot be applied to $h; nothing started"; return 1; }
}

# harness_prep <harness> <session id> <cwd> -> "<config>\t<run dir>\t<config_dir>" for a sandboxed opencode run: makes
# its config_dir and run dir and writes the srt settings (run dir/srt-<id>.json) from the lane sandbox,
# with the item's repo as the cwd; rc 1, said, when it cannot. Run where the run will run: here, or on a
# fleet worker (cmd_start --host, over fleet_host_run), so every path and srt's own package are that
# machine's. An agy run gets only its run dir (AGY_RUNS: the srt settings, its tmp, and the log agent-agy
# keeps, masked from the run), its settings from sandbox_agy_settings.
harness_prep() {
  local h="$1" sid="$2" cwd="$3" why sbx cdir run cfg file
  [[ "$sid" =~ ^[A-Za-z0-9_]+$ ]] || { say "start: $sid is no session id"; return 2; }
  why=$(harness_ready_why "$h") || { say "start: $why"; return 1; }
  sbx=$(harness_sandbox "$h")
  if [ "$(harness_launcher "$h")" = agy ]; then
    mkdir -p "$AGY_RUNS/tmp" || { say "start: no run dir $AGY_RUNS for $h"; return 1; }
    prep_srt "$sbx" "$cwd" "$h" "$AGY_RUNS/srt-$sid.json" sandbox_agy_settings "$AGY_RUNS/tmp" || return 1
    printf '%s\n' "$AGY_RUNS"; return 0
  fi
  cdir=$(jq -r --arg h "$h" '.harnesses[$h].config_dir | sub("^~"; env.HOME)' "$HARNESSES")
  cfg=$(jq -r --arg h "$h" '.harnesses[$h].config | sub("^~"; env.HOME)' "$HARNESSES")
  file=$(dispatch_store harness-key-file --harnesses "$HARNESSES" -- "$h")
  mkdir -p "$cdir" || { say "start: no config_dir $cdir for $h"; return 1; }
  run=$(harness_run_dir "$HARNESSES" "$h")
  cfg=$(realpath -e -- "$cfg") || { say "start: no config $cfg for $h"; return 1; }
  mkdir -p "$run/data" "$run/cache" "$run/state" "$run/tmp" || { say "start: no run dir $run for $h"; return 1; }
  prep_srt "$sbx" "$cwd" "$h" "$run/srt-$sid.json" sandbox_srt_settings --ro "$cfg" --ro "$(realpath -e -- "$file")" --rw "$cdir" || return 1
  printf '%s\t%s\t%s\n' "$cfg" "$run" "$cdir"
}

# store_split_why -> why no worker can see what this machine writes to the store now (store-sync-age --origin's
# red line: a merge conflict with origin, no sync that reached it in 30 minutes, or a log it cannot read), or
# nothing while it is current. A worker starts from its own clone, so a start there would not find its item, and
# reap cannot settle one (stores_fresh) (ar-7271). The line names this machine, the dispatcher: printed after a
# worker's name it read as that worker's store, and razer-laptop's split read as the workstation's (ar-7832).
store_split_why() {
  local out
  out=$(store-sync-age --origin </dev/null 2>&1) && return 0
  echo "the dispatcher $FLEET_HOST's store has not reached origin (${out##*$'\n'}), so a worker's clone would not hold the item it starts"
}

# read_booked -> what every k3s node owes its pods as `hub booked --json` prints it ({node: {cpu, cpu_alloc, mem,
# mem_alloc}}: every pod's requests against allocatable, the CI pool's units, hub-core jobpods.rs `nodes_booked`), or,
# unread, the line saying why. Asked on the machine running the pass, once a probe (probe_hosts keeps it in HOST_BOOKED):
# a worker's ssh shell has no cluster login. Its JSON is the one line that opens with {, so a warning on stderr is no
# read failure. Unread, every worker keeps the whole-machine check and the hosts line says so (booked_why).
read_booked() {
  local out json
  if out=$(hub booked --json 2>&1) && json=$(grep -m1 '^{' <<<"$out") && jq -e 'type == "object"' <<<"$json" >/dev/null 2>&1; then
    printf '%s\n' "$json"; return 0
  fi
  out=${out##*$'\n'}
  echo "${out:-hub booked gave no answer}"
}

# booked_why -> why the cluster's bookings are unread (HOST_BOOKED holds the reason, not JSON), or nothing.
booked_why() { [ -z "$HOST_BOOKED" ] || [[ "$HOST_BOOKED" == '{'* ]] || echo "the cluster's pod bookings are unread ($HOST_BOOKED)"; }

# host_booking <name> -> "<cpu> <mem kB>": the cores the pods on node <name> request (to two places), and the memory their
# requests book, in kB (HOST_BOOKED). A machine that is no k3s node, or an unread cluster, books "0 0".
host_booking() {
  jq -r --arg n "$1" '(.[$n] // {}) as $b | "\((($b.cpu // 0) * 100 | round) / 100) \(($b.mem // 0) / 1024 | floor)"' <<<"$HOST_BOOKED" 2>/dev/null || echo '0 0'
}

# mem_figure -> the mean kB of the settled sessions (s lines older than WAKE_SETTLE_MIN) in the cmd_mem sections on
# stdin, or nothing when there are none or their mean is under 1 kB (a cgroup with no memory accounting reads 0, and
# mem_room divides by the figure).
mem_figure() { awk -v s="$(( WAKE_SETTLE_MIN * 60 ))" '$1 == "s" && $3 >= s { t += $2; n++ } END { if (n && t / n >= 1) printf "%d\n", t / n }'; }

# session_kb [<mem section>] [<fleet kB>] -> the memory, kB, one session is charged: the mean settled session in <mem
# section> (one machine's cmd_mem), else <fleet kB> (probe_hosts: the mean over every worker it read), else 1 GiB, a
# guess no reading backs.
session_kb() {
  local f
  f=$(mem_figure <<<"${1:-}"); echo "${f:-${2:-1048576}}"
}

# mem_room <mem section> [booked kB] [fleet kB] -> "<slots> <young> <share %> <why>": the sessions one machine's memory holds now,
# from its cmd_mem section. Its room is the lesser of MemAvailable above the DISPATCH_HOST_MEM_MIN_PCT floor of
# MemTotal less what its k3s pods book but do not use (the booking less the pods' own memory; all of it when that is
# unread), and its user slice's MemoryMax (a fleet-agent container's own cgroup memory.max, which cmd_mem reads in its place) above the same floor less what the slice holds. From either the young
# sessions (started within WAKE_SETTLE_MIN) are charged the per-session figure (session_kb) less what each holds yet,
# as pending_load charges a start's CPU, and the reserve (the lease's singletons, room for each to double) comes off.
# slots is that room over the figure, young how many sessions are young, share the room over its bound's capacity
# above the floor (room_share), why the arithmetic. Why: a booking taken whole off a MemAvailable that already counts
# what the pods use read hp-victus's 52% free as under the floor (2026-12-08), and a hand-set fleet_max_live held
# razer-laptop at 15 sessions with 18 GB free. When the slice bounds it and its shmem is over a quarter of what it
# holds, the why names that tmpfs, so a starved pass says what holds the room (ar-10135); a worker on an older
# fleet-dispatch sends no shmem field and reads as before.
mem_room() {
  awk -v f="$(session_kb "$1" "${3:-}")" -v b="${2:-0}" -v fl="$DISPATCH_HOST_MEM_MIN_PCT" -v settle="$(( WAKE_SETTLE_MIN * 60 ))" '
    function g(k) { return sprintf("%.1f", k / 1048576) }
    $1 == "mem" { t = $2; a = $3; p = $4; m = $5; s = $6; r = $7; h = $8 }
    $1 == "s" && $3 < settle { n++; if (f > $2) y += f - $2 }
    END {
      if (!t) { print "0 0 0 reported no memory (fleet-dispatch mem; an older fleet-dispatch there: pull its ~/.dotfiles)"; exit }
      u = p == "-" ? b : (b > p ? b - p : 0)
      cap = t * (100 - fl) / 100; room = a - t * fl / 100 - u - y - r
      why = g(a) " GiB available less the " fl "% floor (" g(t * fl / 100) ")"
      if (u > 0) why = why ", the " g(u) " its k3s pods book but do not use"
      if (m != "-") { sc = m * (100 - fl) / 100; sr = sc - s - y - r
        if (sr < room) { room = sr; cap = sc; why = "its slice MemoryMax " g(m) " GiB less the " fl "% floor and the " g(s) " it holds"
          if (h ~ /^[0-9]+$/ && h * 4 > s) why = why ", " g(h) " of it tmpfs (/tmp, /dev/shm)" } }
      if (y > 0) why = why ", " g(y) " charged to " n " young session" (n == 1 ? "" : "s")
      if (r > 0) why = why ", " g(r) " kept for the lease singletons"
      k = room > 0 ? int(room / f) : 0
      printf "%d %d %d %s: %s GiB, %d session%s of %d MiB\n", k, n, (room > 0 ? room * 100 / cap : 0), why, g(room > 0 ? room : 0), k, (k == 1 ? "" : "s"), f / 1024 }' <<<"$1"
}

# cpu_slots <load> <agent cores> <booked cpu> <young> -> the sessions the pace (MAX_LOAD) holds on a worker now, each start
# charged DISPATCH_START_LOAD and each young session (mem_room) counted as one not yet in its load, as pending_load does
# here; nothing when DISPATCH_START_LOAD is 0, so memory alone bounds it, and nothing else bounds a burst
# onto one worker.
cpu_slots() {
  awk -v l="$1" -v c="$2" -v b="$3" -v y="$4" -v m="$MAX_LOAD" -v s="$DISPATCH_START_LOAD" 'BEGIN {
    if (s + 0 <= 0) exit; k = (m * c - l - b - y * s) / s; printf "%d\n", (k > 0 ? k : 0) }'
}

# host_row <name> -> that worker's inventory row (fleet_peer_rows), or nothing.
host_row() { fleet_peer_rows | jq -c --arg n "$1" 'select(.name == $n)'; }

# agent_cores <name> -> how many CPUs its inventory agent_cpus names, the set home-config's agent-host-budget pins its
# sessions to; nothing with none.
agent_cores() { cpuset_count "$(host_row "$1" | jq -r '.agent_cpus // "" | tostring')"; }

# cpuset_count <list> -> how many CPUs a cpuset list ("1-7,9-15") names; nothing for an empty or malformed one.
cpuset_count() {
  [[ "$1" =~ ^[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*$ ]] || return 0
  awk -v s="$1" 'BEGIN { n = split(s, r, ","); for (i = 1; i <= n; i++) c += split(r[i], e, "-") == 2 ? e[2] - e[1] + 1 : 1; print c }'
}

# probe_hosts [worker] -- one ssh to each placed worker, all at once; with <worker>, only that one, placed or
# not (hand_host_why: a hand start asks the one worker it names). In turn, a kick's first probe waited out each
# worker's in a row (13 s with two workers, 2026-12-07, ar-8066).
probe_hosts() {
  local name place listed bad repos out h ready why answers mode d fig gpid='' i=0
  local -a p_name=() p_mode=() p_listed=() p_bad=() p_pid=()
  local -A mem=()
  # A kick's later rounds keep each worker's kit and harnesses from its first full probe, which are about 3 s of ssh
  # a worker (kit, harness-ready), and re-read only its load, memory and repos (mode kept): a kick runs up to
  # KICK_ROUNDS probes within a minute or two (ar-7539). A worker no full probe reached gets one again.
  [ "${KICK:-0}" = 1 ] || HOST_HARN=() HOST_HARN_WHY=() HOST_KIT=()   # mechanism: KICK is cmd_kick's own mark, never a setting
  HOST_PROBE=() HOST_MISSING=() HOST_TAKEN=() HOST_ROOM=()
  fleet_hosts >/dev/null
  # A kick's later rounds keep the first round's read too: it is two Prometheus queries.
  [ "${KICK:-0}" = 1 ] && [ -n "$HOST_BOOKED" ] || HOST_BOOKED=$(read_booked)   # mechanism: KICK is cmd_kick's own mark, never a setting
  d=$(scratch_mktemp -d) && { bot_grants > "$d/grants" & gpid=$!; } || d=''   # the forge bot's grants beside the ssh (bot_grants_keep)
  while IFS='|' read -r name place listed bad repos; do
    [ -z "${1:-}" ] || [ "$name" = "$1" ] || continue
    [ "$place" = true ] || [ -n "${1:-}" ] || continue
    mode=_; [ -z "${HOST_KIT[$name]+x}" ] || mode=kept listed=''
    p_name[i]=$name p_mode[i]=$mode p_listed[i]=$listed p_bad[i]=$bad
    # No temp dir: no probe can be kept, so every worker reads unreachable, as an ssh that failed.
    if [ -n "$d" ]; then
      # shellcheck disable=SC2016,SC2086 # the worker's shell expands these, not this one; listed splits into names
      { fleet_host_run "$name" env FLEET_PROBE_REPOS="$repos" sh -c 'st=$(bash -c ". $HOME/.local/lib/agent-store.sh && store_root" 2>/dev/null); cut -d" " -f1 /proc/loadavg; nproc; command -v wt >/dev/null && test -n "$st" && test -f "$st/.sync/peer" && echo 1 || echo 0; awk '\''/^MemTotal:/ {t = $2} /^MemAvailable:/ {a = $2} END {print t ? int(a * 100 / t) : -1}'\'' /proc/meminfo; test -n "$st" && test -e "$st/.sync/conflict" && echo 1 || echo 0; test -e "$HOME/.notes/.git" && echo 1 || echo 0; bash -c ". $HOME/.local/lib/cpu-temp.sh && read_tctl" 2>/dev/null || echo -; awk '\''/^btime/ {print $2}'\'' /proc/stat 2>/dev/null || echo -; date +%s; echo mem; fleet-dispatch mem 2>/dev/null || :; echo kit; [ "$0" = kept ] || fleet-dispatch kit 2>/dev/null || :; echo missing; for d in $FLEET_PROBE_REPOS; do test -e "$d/.git" || echo "$d"; done; [ $# -eq 0 ] || { echo harnesses; fleet-dispatch harness-ready "$@" 2>/dev/null || :; }' "$mode" $listed 2>/dev/null >"$d/$i"; } &
      p_pid[i]=$!
    fi
    i=$((i + 1))
  # '|', not a tab: IFS collapses a run of tabs, so an empty listed would shift bad into it.
  done < <(fleet_peer_rows | jq -r '(.harnesses // [] | map(tostring)) as $h | [.name, .place, ($h | map(select(test("^[a-z0-9][a-z0-9-]*$"))) | join(" ")), ($h | map(select(test("^[a-z0-9][a-z0-9-]*$") | not) | gsub("[|\n]"; "?")) | join(", ")), (.repos // [] | map(tostring | select(test("^/[^ |]+$"))) | join(" "))] | map(tostring) | join("|")')
  # The trainee lane every item's route reads (host_agent), in this shell while the ssh runs: the per-item loops after
  # a probe (pick_item, room_fits, unplaced) call host_agent in a subshell, so unread here each ran `model-lane trainee`,
  # 2 s an item, and held passes at the 30m RuntimeMaxSec from 2026-12-09 (ar-8959). A one-worker probe (hand_host_why) routes nothing.
  [ -n "${1:-}" ] || trainee_load
  for i in "${!p_name[@]}"; do
    name=${p_name[i]} mode=${p_mode[i]} listed=${p_listed[i]} bad=${p_bad[i]}
    if [ -n "${p_pid[i]:-}" ] && wait "${p_pid[i]}" && out=$(cat "$d/$i"); then
      HOST_PROBE[$name]=$(sed '/^mem$/,$d' <<<"$out" | tr '\n' ' ')
      mem[$name]=$(sed '1,/^mem$/d; /^kit$/,$d' <<<"$out" | grep -E '^(mem|s) ')
      HOST_MISSING[$name]=$(sed '1,/^missing$/d; /^harnesses$/,$d' <<<"$out")
      [ "$mode" = _ ] || continue
      HOST_KIT[$name]=$(sed '1,/^kit$/d; /^missing$/,$d' <<<"$out" | tr '\n' ' ')
      ready='' why=${bad:+"$bad: not a harness name ([a-z0-9-]), so its probe never asks"} answers=$'\n'"$(sed '1,/^harnesses$/d' <<<"$out")"$'\n'
      for h in $listed; do
        case $answers in
          *$'\n'"$h"$'\n'*) ready+="${ready:+ }$h" ;;
          *$'\n'"$h: "*) why+="${why:+; }$(grep -m1 "^$h: " <<<"$answers")" ;;
          *) why+="${why:+; }$h: no answer from its fleet-dispatch harness-ready (an older fleet-dispatch there)" ;;
        esac
      done
      HOST_HARN[$name]=$ready HOST_HARN_WHY[$name]=$why
    else
      HOST_PROBE[$name]=unreachable
    fi
  done
  [ -z "$d" ] || { bot_grants_keep "$gpid" "$d/grants"; rm -rf "$d"; }
  fig=$( (( ${#mem[@]} )) && printf '%s\n' "${mem[@]}" | mem_figure)
  for name in "${!HOST_PROBE[@]}"; do HOST_ROOM[$name]=$(host_room "$name" "${mem[$name]:-}" "$fig"); done
}

# host_room <name> <mem section> <fleet kB> -> "<slots> <young> <memory share %> <sessions|-> <why>" after a probe
# (probe_hosts), which it keeps as HOST_ROOM[<name>]: the light sessions a worker takes, the lesser of its memory's room
# (mem_room over its cmd_mem section) and its pace's (cpu_slots), the sessions it holds (- when it reported no memory),
# and what bounds them. 0 for a worker that did not answer. Measured, not counted: fleet_max_live held razer-laptop at 15 sessions with 18 GB free,
# load 3.5 on 16 threads (2026-12-08).
host_room() {
  local load cores bcpu bkb k y sh why c n=-
  [ "${HOST_PROBE[$1]}" != unreachable ] || { echo '0 0 0 -'; return; }
  read -r load cores _ <<<"${HOST_PROBE[$1]}"
  read -r bcpu bkb <<<"$(host_booking "$1")"
  read -r k y sh why <<<"$(mem_room "$2" "$bkb" "$3")"
  [ -z "$2" ] || n=$(grep -c '^s ' <<<"$2" || true)
  cores=$(host_cores "$1" "${cores:-1}")
  c=$(cpu_slots "${load:-0}" "$cores" "$bcpu" "$y")
  if [ -n "$c" ] && [ "$c" -lt "$k" ]; then
    k=$c why="load $load, $bcpu cores its k3s pods book and $y young session$([ "$y" = 1 ] || echo s) at $DISPATCH_START_LOAD each, under the $MAX_LOAD pace on $cores cores: $c session$([ "$c" = 1 ] || echo s)"
  fi
  echo "$k $y $sh $n $why"
}

# host_free <name> -> the run units free on a probed worker: its room's slots (HOST_ROOM) less what this pass's starts
# there took since (HOST_TAKEN, start_units).
host_free() { local k=${HOST_ROOM[$1]:-0}; echo $(( ${k%% *} - ${HOST_TAKEN[$1]:-0} )); }

# workers_free -> the run units free on every placed worker that takes a session now (host_why), from the
# last probe_hosts: the room a pass adds to this machine's own. pass_room and headroom both read it, so the
# headroom the rail shows judges the room the pass starts into.
workers_free() {
  local h n=0
  for h in "${!HOST_ROOM[@]}"; do [ -n "$(host_why "$h")" ] || n=$(( n + $(host_free "$h") )); done
  echo "$n"
}

# host_runs <name> <harness> -- the harness's launcher is in that worker's kit (probe_hosts), and
# past claude the worker lists the harness in fleet_harnesses and its probe found it ready: a worker
# runs only the harness it has, and a non-Claude one only by assignment. Under DISPATCH_SANDBOX_PROFILE
# the kit needs srt too, so a pass places no item start --host would refuse (host_start_why).
host_runs() {
  host_has "${HOST_KIT[$1]:-}" "$(harness_launcher "$2")" || return 1
  [ -z "$DISPATCH_SANDBOX_PROFILE" ] || host_has "${HOST_KIT[$1]:-}" srt || return 1
  [ "$2" = claude ] || host_has "${HOST_HARN[$1]:-}" "$2"
}

# host_why <name> [units] -> why that worker takes no session of <units> run units (default 1) now, or
# nothing. Its pace is this runner's (MAX_LOAD) over its own load plus the CPU its k3s pods book (host_booking) and its
# young sessions' starts, on its agent cores (host_cores); its room is the sessions its measured memory and pace hold
# (host_free), a heavy item taking 2 and a light one 1 (weight_units), as they do here.
host_why() {
  local p="${HOST_PROBE[$1]:-}" need="${2:-1}" load cores ready conflict notes tctl split bcpu young pend acores agent free n
  [ -n "$p" ] || { echo "$1 is not placed (fleet_place false, or not in $FLEET_HOSTS_GROUP)"; return; }
  if [ "$p" = unreachable ]; then
    echo "$1 did not answer over ssh"
    return
  fi
  # A call to it ran past the ssh deadline after the probe: _fh_ssh marked it for the run and skips it, so a start placed there fails.
  if fleet_host_wedged "$1"; then
    echo "$1 did not answer over ssh earlier in this run"
    return
  fi
  # Read on each call, not once a pass with the probe: a store-sync-age call is about 10 ms.
  split=$(store_split_why); [ -z "$split" ] || { echo "$1: $split"; return; }
  read -r load cores ready _ conflict notes tctl _ <<<"$p"
  read -r bcpu _ <<<"$(host_booking "$1")"
  [ "$ready" = 1 ] || { echo "$1 has no wt, or a store that is not a peer clone (store-sync join), or no agent-store.sh to find it"; return; }
  [ "${conflict:-0}" = 0 ] || { echo "$1: its store is in a merge conflict with origin (.sync/conflict in its store), so a session's queue writes cannot reach origin: resolve it there (QUEUE.md, Troubleshooting)"; return; }
  # notes is empty only from a probe older than this field, which reads as having a clone.
  [ "${notes:-1}" = 1 ] || { echo "$1 has no ~/.notes clone, so its notes and board commands fail: clone the vault there (notes-sync-bootstrap.sh, NOTES_SYNC_SETUP.md)"; return; }
  # srt and ghwf are no harness: a kit of only those runs nothing.
  [ -n "$(sed -E 's/\<(srt|ghwf)\>//g; s/ //g' <<<"${HOST_KIT[$1]:-}")" ] || { echo "$1 reports no harness it runs (fleet-dispatch kit there: claude with every account signed in, codex, opencode; an older fleet-dispatch has no kit verb: pull its ~/.dotfiles; an unsigned account: fleet-node signin there)"; return; }
  read -r _ young _ n _ <<<"${HOST_ROOM[$1]:-0 0 0 -}"
  [ "$n" != - ] || { echo "$1 did not report its memory (fleet-dispatch mem there; an older fleet-dispatch has no mem verb: pull its ~/.dotfiles)"; return; }
  # tctl is empty from a probe older than this field and - with no sensor: neither holds. At the critical mark a
  # worker holds at any load: tuf-b550 powered off at 110 C at under 1x cores (2026-11-25, ar-6357).
  if [[ "${tctl:-}" =~ ^[0-9]+([.][0-9]+)?$ ]] && awk -v t="$tctl" -v c="$FLEET_CRIT_TCTL" 'BEGIN { exit !(t + 0 >= c + 0) }'; then
    echo "$1: CPU at $tctl C is at or over the $FLEET_CRIT_TCTL C critical mark"
    return
  fi
  acores=$(agent_cores "$1"); agent=${acores:+agent }; acores=${acores:-${cores:-1}}
  pend=$(awk -v b="$bcpu" -v y="$young" -v s="$DISPATCH_START_LOAD" 'BEGIN { print b + y * s }')
  if dispatch_store over-pace --max "$MAX_LOAD" "$load" "$acores" "$pend"; then
    if awk -v b="$bcpu" 'BEGIN { exit !(b + 0 > 0) }'; then
      echo "$1: load $load plus the $bcpu cores its k3s pods book (hub booked), on $acores ${agent}cores, is over the $MAX_LOAD pace"
    elif [ "$young" -gt 0 ]; then
      echo "$1: load $load plus $young young session$([ "$young" = 1 ] || echo s) at $DISPATCH_START_LOAD each, on $acores ${agent}cores, is over the $MAX_LOAD pace"
    else
      echo "$1: load $load on $acores ${agent}cores is over the $MAX_LOAD pace"
    fi
    return 0
  fi
  free=$(host_free "$1")
  [ "$free" -ge "$need" ] || echo "$1 has room for $free more session$([ "$free" = 1 ] || echo s)$([ "$need" = 1 ] || echo ", and a heavy item takes $need") ($(cut -d' ' -f5- <<<"${HOST_ROOM[$1]}"))"
  return 0
}

# hand_host_why <host> <item json> -> why a hand start of the item on that worker would overfill it, or nothing:
# host_why's own answer (its measured memory room, its pace), from a probe of that one worker
# now, as a pass reads it. A pass's start is placed by host_why already, so only a hand start asks. About 29 hand
# starts OOM-rebooted razer-laptop 2026-12-05, when only a pass checked its room (ar-8162).
hand_host_why() {
  probe_hosts "$1"
  host_why "$1" "$(weight_units "$(jq -r '.weight // "light"' <<<"$2")")"
}

# host_cores <name> <nproc> -> the cores a worker's pace divides by: its agent_cores, else the nproc its probe read.
host_cores() { local a; a=$(agent_cores "$1"); echo "${a:-${2:-1}}"; }

# remote_open -- some fleet worker takes a session now.
remote_open() {
  local n
  for n in "${!HOST_PROBE[@]}"; do [ -n "$(host_why "$n")" ] || return 0; done
  return 1
}

# host_agent <item json> -> the harness a start of the item runs (route_unplaced), which a worker must run, or nothing
# when the item stays on this machine by design: a red (see below), a cloud-ok or trainee-batch tag, a lease_item (needs:lease, needs:cluster
# or bot-read) when this machine holds the lease it needs or no machine is known to (lease_host; host_takers names
# only that holder for one), a thread it resumes here, or
# a stack on an open PR (stacked_on: only a worktree here builds on it, stack_base, so a --host start refuses it).
# A heavy item and a plan item go too: a worker runs no Unity editor (tests run on the runner pool),
# and it reads the plan file from its store peer clone, which carries ~/.agent/plans (ar-2891).
# host_takers and unplaced both read it, so the gap report never drifts from placement. A caller that asks it for one
# item several times (pick_item, unplaced) sets HOST_AGENT_IT to the item and HOST_AGENT_IS to its answer, read once.
host_agent() {
  [ "${HOST_AGENT_IT-}" != "$1" ] || { [ -z "${HOST_AGENT_IS:-}" ] || echo "$HOST_AGENT_IS"; return 0; }
  local agent login=''
  if lease_item "$1"; then login=$(lease_host "$1") && [ -n "$login" ] || return 0; fi
  # A red stays here, unless it needs the cluster login another machine holds: its session found it cannot
  # fix the red here, and nowhere else may start it (lease_why). Red ar-7312, needs:cluster after its
  # first run found no rbw on razer-laptop, sat 10h unstartable and held queue-age red (ar-4554).
  [ -n "$login" ] || ! is_red "$1" || return 0
  jq -e '(.stacked_on // "") == "" and ((" " + (.tags // "") + " ") | (contains(" cloud-ok ") or contains(" trainee-batch ")) | not)' <<<"$1" >/dev/null || return 0
  # A trainee floor start runs on the harness the floor chose for it, so the worker must run that one.
  if [ "${TRAINEE_PASS:-0}" = 1 ] && [ -n "${TRAINEE_HARNESS:-}" ]; then agent=$TRAINEE_HARNESS; else agent=$(route_unplaced "$1"); fi
  [ -z "$(resume_thread "$1" "$agent")" ] || return 0
  echo "$agent"
}

# route_unplaced <item json> [verdict json] -> the harness route picks with no host placed, from <verdict> (place_verdict's
# fresh one), else the item's cached verdict (lane_cached), and the caller's account room (ACCT_RC, ACCT_ROWS), read now
# when it read none; the item's own agent when route picks none.
# ROUTE_UNPLACED: it asks which harness the item runs on anywhere, so route skips the login-here check of a start here.
route_unplaced() {
  local PLACE_HOST='' ROUTE_HARNESS='' ROUTE_MODEL='' ROUTE_WHY='' ROUTE_UNPLACED=1 v=${2:-}
  local ACCT_RC=${ACCT_RC-} ACCT_ROWS=${ACCT_ROWS-} ACCT_DIR=${ACCT_DIR-} ACCT_WHY=${ACCT_WHY-} ACCT_PAST_PACE=${ACCT_PAST_PACE-}
  [ -n "$ACCT_RC" ] || { ACCT_RC=0; acct_room || ACCT_RC=$?; }
  [ -n "$v" ] || v=$(lane_cached "$(jq -r .slug <<<"$1")")
  if route "$1" "$v"; then echo "$ROUTE_HARNESS"; else jq -r '.agent // "claude"' <<<"$1"; fi
}

# host_lacks_clone <name> <dir> -- the worker's probe found no checkout at <dir> though the roster lists it
# (fleet_repos, fleet_repos_extra): the play that clones it has not run or failed there, and a start would
# die in the worker's wt ("not a directory"), leaving the item queued for the next pass to try again
# (razer-laptop, unity-core-playground, 2026-11-24, ar-5245). A worker the probe could not reach lacks nothing.
host_lacks_clone() {
  case $'\n'"${HOST_MISSING[$1]:-}"$'\n' in *$'\n'"$2"$'\n'*) return 0 ;; *) return 1 ;; esac
}

# slot_full_mark <host> <dir>, slot_full [<host> <dir>] -- a start this process found no free worktree slot of the repo at
# <dir> on <host> ('' is this machine): wt new exited EX_TEMPFAIL (start_fresh's rc 8, start_item_done). For the rest of the
# pass place_host passes that worker over, pick_holds holds a start here and round_slot_hold the round's picks not yet launched, so a full slot pool costs the launches of the
# launch wave that found it (start_round_run; start_item_done marks it once they report), not a failed round after round until fail_run ends the pass (ar-9531). A pass or kick is one process, so the next one tries again. With no
# arguments slot_full says whether any start found a full pool, so a caller skips its lookups in the usual pass.
# The map is these two functions' own memo, as _liveness_memo is run_liveness's: nothing else reads or writes it.
declare -gA _slot_full=()
slot_full_mark() { _slot_full[${1:-.}]+="$2"$'\n'; }
slot_full() {
  [ "${#_slot_full[@]}" -gt 0 ] || return 1
  [ $# -gt 0 ] || return 0
  case $'\n'"${_slot_full[${1:-.}]:-}" in *$'\n'"$2"$'\n'*) return 0 ;; *) return 1 ;; esac
}

# here_runs <item json> -- this machine can start the item: it has the project's checkout, its harness's
# login (here_harness_why), and for a needs:cluster or bot-read item it holds the tools lease (lease_why). An item
# it cannot run goes to the workstation before it is tried here (pick_item): with razer-laptop holding the lease,
# unity-core, tilecast and audio are cloned only on the workstation, and the agy, codex and cluster logins are only there.
here_runs() {
  local dir
  dir=$(project_repo_path "$(jq -r .project <<<"$1")")
  [ -n "$dir" ] && [ -d "$dir" ] && [ -z "$(lease_why "$1" '')" ] && [ -z "$(workflow_scope_why "$1" '')" ] && [ -z "$(here_harness_why "$1")" ]
}

# here_harness_why <item json> -> why this machine cannot run the item's harness (host_agent), here_source_why's
# answer for it. Nothing for an item that stays here by design: route refuses its harness at the start instead.
here_harness_why() {
  local agent
  agent=$(host_agent "$1")
  [ -z "$agent" ] || here_source_why "$agent"
}

# here_source_why <harness> -> why this machine cannot run <harness>: its source's row in the claude-acct sources
# file names other hosts (host=, `claude-acct source-host`), where its login is. Nothing for claude or a source this
# machine reads. razer-laptop has the agy and codex binaries but neither login, so its kit alone cannot tell (ar-7623).
# It reads here_src_home, which a caller in the pass's own shell fills first (here_src_read), as a $(...) fill is lost.
here_source_why() {
  local src
  [ "$1" != claude ] || return 0
  src=$(harness_source "$1"); [ -n "$src" ] || return 0
  here_src_read "$src"
  [ -z "${here_src_home[$src]}" ] || echo "$1 spends $src, whose login is on ${here_src_home[$src]} (host= in the claude-acct sources file)"
}

# here_src_read <source> -- fill here_src_home[<source>] with `claude-acct source-host` once a shell: route
# calls it in the pass's shell for each source it asks of a start here, as pick_item walks every queued item each start.
declare -gA here_src_home=()
here_src_read() { [ -n "${here_src_home[$1]+set}" ] || here_src_home[$1]=$(claude-acct source-host "$1" 2>/dev/null); }

# place_harness_why <harness> <source> -- rc 0, the reason in route's pwhy (bash scope is dynamic), when route's start cannot run <harness> where it
# lands: placed on a worker (PLACE_HOST) that does not run it, or here, which lacks its source's login (here_source_why:
# razer-laptop held the lease and started codex items, which exit 'Not logged in', ar-9433). route_unplaced's ask
# (ROUTE_UNPLACED) wants the harness anywhere, so it skips the login. Called in route's own shell, so here_src_read's fill holds.
place_harness_why() {
  pwhy=''
  if [ -n "${PLACE_HOST:-}" ]; then
    ! host_runs "$PLACE_HOST" "$1" || return 1
    pwhy="placed on $PLACE_HOST, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)"; return 0
  fi
  [ "${ROUTE_UNPLACED:-0}" = 0 ] || return 1   # mechanism: route_unplaced's own mark
  here_src_read "$2"
  pwhy=$(here_source_why "$1")
  [ -n "$pwhy" ] || return 1
  pwhy="${pwhy#"$1 "}, and this start is here"
}

# here_clone_why <item json> -> why this machine cannot cut the item's worktree (no checkout at the repo its
# project maps, or, for an item stacked on one open PR, none of that PR's repo: stack_dir), or nothing; a project that
# maps none is start_fresh's to refuse. pick_holds reads it before a start here: razer-laptop
# held the lease with no unity-core clone, and each pass no worker took a unity-core item it started one
# there, which failed in start_fresh, 60 FAILED runs on 2026-12-03 and 12-04 (ar-7614); a validate item stacked on
# unity-core-harness#49 failed in wt every pass the same way (ar-9037).
here_clone_why() {
  local p dir on ref
  p=$(jq -r .project <<<"$1"); dir=$(project_repo_path "$p")
  [ -n "$dir" ] || return 0
  [ -d "$dir" ] || { echo "this machine has no checkout of $dir"; return 0; }
  on=$(jq -r '.stacked_on // empty' <<<"$1")
  [ -n "$on" ] || return 0
  ref=${on#*=}
  stack_dir "$ref" "$p" "$dir" >/dev/null || echo "this machine has no checkout of ${ref%#*}, whose open PR #${ref##*#} it is stacked on"
}

# host_takers <item json> -> the roster's workers provisioned for this item, one name a line: an
# item with no cloud route, heavy or light, plan or none (host_agent), in a repo the worker has cloned (fleet_repos,
# fleet_repos_extra), on a harness the worker runs (host_runs: its kit, and past claude fleet_harnesses, probed ready).
# A codex item that resumes its thread (the rollout is in this machine's ~/.codex, item_rollout),
# a trainee batch review (it reads the diffs in this machine's TRAINEE_DIR), a red (its watch state,
# runner logs and units are this lease holder's, and its probe needs this machine's mounts and
# kubeconfig: ar-3613 reached razer-laptop, which has neither; a red canary too, and a red no floor
# starts here waits for this machine; a red tagged needs:cluster goes to the tools lease holder, host_agent) and other harnesses stay here. Roster order. With
# "first", only the workers whose fleet_first names a class of the item, the item's own
# canary (`from: canary`, CANARY_JQ), and trainee for a trainee floor start (TRAINEE_PASS); an item with neither has none.
# A lease_item (a needs:cluster item, or one whose repo grants the forge bot less than write, bot_read_item: a worker
# pushes and merges as that bot, ar-8450; or a needs:lease one) has one taker at most: the worker that holds its lease (lease_host).
host_takers() {
  local dir classes=null agent name only=
  if [ "${2:-}" = first ]; then
    classes=$(jq -c --arg tr "${TRAINEE_PASS:-0}" "$CANARY_JQ"'[if canary_item then "canary" else empty end, if $tr == "1" then "trainee" else empty end]' <<<"$1")
    [ "$classes" != '[]' ] || return 0
  fi
  agent=$(host_agent "$1"); [ -n "$agent" ] || return 0
  ! lease_item "$1" || only=$(lease_host "$1")
  dir=$(project_repo_path "$(jq -r .project <<<"$1")"); [ -n "$dir" ] || return 0
  while IFS= read -r name; do
    host_runs "$name" "$agent" || continue
    ! host_lacks_clone "$name" "$dir" || continue
    ! dispatch_store item-tag needs:workflow-scope <<<"$1" || host_has "${HOST_KIT[$name]:-}" ghwf || continue
    echo "$name"
  # bounded: classes is at most ["canary","trainee"]
  done < <(fleet_peer_rows | jq -sr --arg d "$dir" --argjson c "$classes" --arg o "$only" 'map(select(.repos | index($d)) | select($o == "" or .name == $o)
    | select($c == null or any(.first[]?; . as $x | $c | index($x)))) | .[].name')
}

# room_share <memory share %> <load> <cores> [booked cpu] [starts] -> the free share of a host, a whole percent (rounded,
# so a float sum such as 24.99 reads 25): the lesser of its memory's (mem_room's share, the room above its floor over
# what the floor leaves) and the pace's CPU headroom (MAX_LOAD x cores less load, the cores its pods book and
# DISPATCH_START_LOAD for each start not yet in its load) over that capacity. A host is as full as its fullest
# resource (least-loaded scheduling). place_host ranks the workers by it.
room_share() {
  awk -v m="$1" -v l="$2" -v c="$3" -v bc="${4:-0}" -v n="${5:-0}" -v mx="$MAX_LOAD" -v sl="$DISPATCH_START_LOAD" 'BEGIN {
    cap = c * mx; s = cap > 0 ? (cap - l - bc - n * sl) * 100 / cap : 0
    if (m < s) s = m
    printf "%.0f\n", s < 0 ? 0 : s }'
}

# host_share <name> -> that worker's free share (room_share), from the probe probe_hosts made, less what this pass's
# starts there took since (host_free against the probe's slots): each takes its slot's part of the memory share and
# counts as a start in its CPU, so a pass spreads its starts over the workers.
host_share() {
  local load cores bcpu k y sh free
  read -r load cores _ <<<"${HOST_PROBE[$1]:-}"
  read -r bcpu _ <<<"$(host_booking "$1")"
  read -r k y sh _ <<<"${HOST_ROOM[$1]:-0 0 0 -}"; free=$(host_free "$1")
  [ "$k" -le 0 ] || sh=$(( sh * free / k ))
  room_share "$sh" "${load:-0}" "$(host_cores "$1" "${cores:-1}")" "$bcpu" "$(( y + k - free ))"
}

# place_host <item json> [first|last] -> the worker host_takers names that takes a session of the
# item's run units (weight_units) now, has a free worktree slot of its repo as far as this pass knows (slot_full),
# and has the most free room (host_share); the first in roster order on a tie. The workstation (the roster row with `local`, its ansible_connection) is a worker only while
# another peer holds the lease, and it goes last whatever host that is: only "last" names it, and
# pick_item asks for it after this machine's own room. With razer-laptop holding the lease the
# workstation was its roomiest worker and took 211 of 580 starts 12-03 to 12-05 (ar-7609).
# A worker an earlier run of the item was OOM-killed on (`oom:`, a list settle_item adds to) is never its place: can-we-right-merry-moler-p2
# was OOM-killed twice on hp-victus and needed a hand start elsewhere (ar-9741). A reboot or an unanswered host is no mark on it.
place_host() {
  local name need share best='' top=-1 ws dir='' oom
  [ ${#HOST_PROBE[@]} -gt 0 ] || return 1
  need=$(weight_units "$(jq -r '.weight // "light"' <<<"$1")")
  ! slot_full || dir=$(project_repo_path "$(jq -r .project <<<"$1")")
  oom=" $(jq -r '.oom // empty' <<<"$1") "
  ws=$'\n'$(fleet_peer_rows | jq -r 'select(.local == true) | .name')$'\n'
  while IFS= read -r name; do
    case $ws in *$'\n'"$name"$'\n'*) [ "${2:-}" = last ] || continue ;; *) [ "${2:-}" != last ] || continue ;; esac
    [[ "$oom" != *" $name "* ]] || continue
    [ -n "${HOST_PROBE[$name]:-}" ] && [ -z "$(host_why "$name" "$need")" ] || continue
    [ -z "$dir" ] || ! slot_full "$name" "$dir" || continue
    share=$(host_share "$name")
    [ "$share" -gt "$top" ] && { best=$name top=$share; }
  done < <(host_takers "$1" "${2:-}")
  [ -n "$best" ] || return 1
  echo "$best"
}

# place_ahead <item json> -> the worker the item goes to ahead of this machine: one whose fleet_first names
# its class, else the roomiest other worker (place_host), else the workstation when this machine cannot
# run the item (here_runs). pick_item tries this machine's own room next, and the workstation last.
place_ahead() {
  place_host "$1" first || place_host "$1" || { ! here_runs "$1" && place_host "$1" last; }
}

# place_verdict <item json> <verdict json> -> the worker the pick (PLACE_HOST, '' for here) moves to, none when it stays: one that runs the harness its
# fresh verdict routes it to (route_unplaced), when where it was placed does not (place_harness_why). pick_item places by
# host_agent, which reads only lane_cached, and lane_cache keeps only the verdicts no source took, so a routable item was
# placed for claude and route then refused its trial: from 2026-12-18T13:32Z to 12-19T15:35Z every sonnet feat/m pick
# that ran claude was placed on hp-victus (no codex) or here (no codex login), and codex:sol ran only on picks the
# workstation took (ar-10376). Roomiest taker first, then the workstation (place_host last); with none it stays, and route
# goes down the verdict's candidates. start_item_prep calls it between lane_pick and route and keeps the move in r_host, which round_picks books units on.
place_verdict() {
  [ -n "$2" ] && [ ${#HOST_PROBE[@]} -gt 0 ] && [ "${TRAINEE_PASS:-0}" = 0 ] || return 0   # mechanism: the trainee floor's own mark
  [ -n "${PLACE_HOST:-}" ] || [ -n "$(host_agent "$1")" ] || return 0   # it stays here by design (host_agent)
  local h pwhy host slug HOST_AGENT_IT='' HOST_AGENT_IS='' from=${PLACE_HOST:-${FLEET_HOST:-this machine}}
  h=$(route_unplaced "$1" "$2")
  [ -z "$(resume_thread "$1" "$h")" ] || return 0
  place_harness_why "$h" "$(harness_source "$h")" || return 0
  slug=$(jq -r .slug <<<"$1")
  if host=$(HOST_AGENT_IT=$1 HOST_AGENT_IS=$h; place_host "$1" || place_host "$1" last); then
    say "queue item $slug moves from $from to $host: its lane verdict runs it on $h, and $pwhy"
    echo "$host"
  else
    say "queue item $slug stays on $from: its lane verdict runs it on $h, $pwhy, and no fleet worker that runs $h has room"
  fi
}

# oom_here <item json> -- an earlier run of the item was OOM-killed on this machine (`oom:` lists $FLEET_HOST): place_host
# skips that worker, and pick_item starts it here no more than there, for the peer it was killed on can hold the lease (ar-9741).
oom_here() {
  [ -n "${FLEET_HOST:-}" ] && [[ "$1" == *'"oom":"'?* ]] && [[ " $(jq -r '.oom // empty' <<<"$1") " == *" $FLEET_HOST "* ]]
}

# stuck_on <worker> -> how many of its Claude items, started over DISPATCH_REAP_GRACE ago, have no
# transcript there for any session id they record. Claude writes <id>.jsonl on its first turn, so one
# with none never got past its start: on 2026-11-18, 27 sat on razer-laptop's first-run screen and
# nothing paged. agent-panel is no witness: it does not check that a transcript exists.
# Nothing when the worker does not answer. stdin: the active queue as `agent-queue list --json`, read once
# for every worker. One find over main's projects dir, which `claude-acct link` shares into every account
# (so a session moved between accounts is still found), plus every account's own in the accounts file for
# one not linked yet, whatever its item records; -H follows a start point that is that shared link.
stuck_on() {
  local started sids s name d n=0 rc=0 found items=() names=() dirs=(.claude/projects)
  while IFS=$'\037' read -r started sids; do
    past_reap_grace "$started" || continue
    items+=("$sids")
    for s in $sids; do names+=(-o -name "$s.jsonl"); done
  done < <(jq -r --arg h "$1" '
    select(.host == $h and .state != "queued" and (.agent // "claude") == "claude" and (.sessions // "") != "")
    | [(.started // ""), .sessions] | join("\u001f")' 2>/dev/null)
  [ ${#items[@]} -gt 0 ] || { echo 0; return 0; }
  while IFS=$'\037' read -r name d; do [ -z "$d" ] || dirs+=("${d#"$HOME"/}/projects"); done < <(accounts)
  mapfile -t dirs < <(printf '%s\n' "${dirs[@]}" | sort -u)
  # A dir missing there is find's rc 1, not an answer missing; 255 is ssh's own.
  found=$(fleet_host_run "$1" find -H "${dirs[@]}" -maxdepth 2 \( "${names[@]:1}" \) -printf '%f\n' 2>/dev/null) || rc=$?
  [ "$rc" -ne 255 ] || return 0
  for sids in "${items[@]}"; do
    for s in $sids; do grep -qxF "$s.jsonl" <<<"$found" && continue 2; done
    n=$(( n + 1 ))
  done
  echo "$n"
}

# host_size <name> -> a probed worker's measured size: the sessions it held at the probe (its cmd_mem) plus the ones its
# room took then (HOST_ROOM), so this pass's starts there move its free, not its size; nothing for one that did not
# report its memory.
host_size() { local k n; read -r k _ _ n _ <<<"${HOST_ROOM[$1]:-0 0 0 -}"; [ "$n" = - ] || echo $(( n + k )); }

# host_sizes -> {"<worker>": <size>} for each worker the last probe read (host_size), which headroom keeps so a
# worker's fleet-assess publishes its own (run_units, fleet_run_units_max) from the store's copy.
host_sizes() {
  local h
  for h in "${!HOST_PROBE[@]}"; do printf '%s\t%s\n' "$h" "$(host_size "$h")"; done |
    jq -Rn '[inputs | split("\t") | select(.[1] != "") | {key: .[0], value: (.[1] | tonumber)}] | from_entries'
}

# host_rows [active queue JSON] -- one `hosts --json` line per worker in the roster but this machine, from the probe this
# process holds (probe_hosts, and each start's HOST_TAKEN since): cmd_hosts prints them, hosts_write stores them. Its
# max_live is its measured size, the sessions it holds plus the ones its room takes (free), and room_why what bounds that.
# With no queue (none given, or agent-queue did not answer), stuck is null, never a guessed 0: stuck_on is one
# ssh per worker, and no reader of the snapshot wants it. [fails] is host_fails' object when the caller read it already.
# A row that does not build stops it, status 1.
host_rows() {
  local h name fails=${2:-}
  [ -n "$fails" ] || fails=$(host_fails)
  jq -e 'type == "object"' <<<"$fails" >/dev/null 2>&1 || fails='{}'
  while IFS= read -r h; do
    [ -n "$h" ] || continue
    name=$(jq -r .name <<<"$h")
    # bounded: one fail count per fleet host, a handful
    jq -c --arg p "${HOST_PROBE[$name]:-}" --arg f "$([ -z "${HOST_ROOM[$name]+x}" ] || host_free "$name")" --arg w "$(host_why "$name")" --arg s "$([ -z "${1:-}" ] || stuck_on "$name" <<<"$1")" \
      --arg hr "${HOST_HARN[$name]:-}" --arg hw "${HOST_HARN_WHY[$name]:-}" --arg k "${HOST_KIT[$name]:-}" --arg ms "${HOST_MISSING[$name]:-}" \
      --arg al "$(host_alerts "$name")" --argjson fl "$fails" \
      --arg bk "$(host_booking "$name")" --arg bw "$(booked_why)" --arg cp "$(agent_cores "$name")" \
      --arg z "$(host_size "$name")" --arg rw "$(cut -d' ' -f5- <<<"${HOST_ROOM[$name]:-}")" \
      '{name, dest, place, max_live: ($z | tonumber? // null), free: ($f | tonumber? // null), room_why: $rw, stuck: ($s | tonumber? // null), probe: $p, kit: ($k | split(" ") | map(select(. != ""))), why: $w, repos,
        agent_cores: ($cp | tonumber? // null), booked: ($bk | split(" ") | if length == 2 then {cpu: (.[0] | tonumber? // 0), mem_kb: (.[1] | tonumber? // 0)} else null end), booked_why: $bw,
        harnesses: (.harnesses // []), harness_ready: ($hr | split(" ") | map(select(. != ""))), harness_why: $hw, missing: ($ms | split("\n") | map(select(. != ""))),
        boot: (($p | split(" ")[7]? // "") | tonumber? // null), probed: (($p | split(" ")[8]? // "") | tonumber? // null), alerts: ($al | split("\n") | map(select(. != ""))), fails: ($fl[.name] // null)}' <<<"$h" || return 1
  done < <(fleet_peer_rows)
}

# host_alerts <name> -> the alerts firing with <name> as their label, one a line: the alertmanager-fleet watch's
# evidence (ALERTS_WATCH under TRIAGE_WATCH_STATE) lists one `<alert> <label>` line for each, while the watch
# reads TRIP. Nothing while it reads OK, whose file may still hold the last trip's lines, or when it is unread:
# a bar line that names no alert is one that could not be read, and the bar says nothing more.
host_alerts() {
  local d="${TRIAGE_WATCH_STATE:-$HOME/.local/state/watch-companion}"
  [ "$(cat "$d/$ALERTS_WATCH.state" 2>/dev/null)" = TRIP ] || return 0
  awk -v h="$1" '$2 == h && $1 ~ /^[A-Za-z][A-Za-z0-9_]*$/ { print $1 }' "$d/$ALERTS_WATCH.out" 2>/dev/null | sort -u
}

# host_fails [<holder> <tenure epoch>] -> one JSON object, {"<worker>": {"failed": n, "total": n}}: the sessions that
# ended on each worker in the last HOST_FAIL_DAYS days (a done item with a host:, none of them cancelled), and how
# many of those outcomes were `failed`. The lease holder's own sessions carry no host: (or its own name, which settle
# reads as none), and one the last holder started is no more this one's, so <holder> gets those started since its tenure
# began (lease_tenure), compared as epochs since a start may carry fractional seconds; with a tenure
# shorter than the window its entry carries `since`, that epoch, which the bar's line names in place of the window.
# {} when agent-queue does not answer, never a failure: the snapshot is then written without it.
host_fails() {
  local since
  since=$(date -u -d "$HOST_FAIL_DAYS days ago" +%FT%TZ)
  agent-queue list --json --state done --since "${HOST_FAIL_DAYS}d" 2>/dev/null | jq -cs --arg since "$since" --arg me "${1:-}" --arg ten "${2:-}" '
    def rate: {failed: (map(select(.outcome == "failed")) | length), total: length};
    map(select((.outcome // "") != "cancelled" and (.finished // "") >= $since))
    | (map(select((.host // "") != "" and .host != $me)) | group_by(.host) | map({key: .[0].host, value: rate}) | from_entries)
      + (($ten | tonumber? // null) as $t | if $me == "" or $t == null then {} else
          {($me): (map(select((.host // "" | . == "" or . == $me)
                     and ((.started // "" | sub("\\.[0-9]+"; "") | fromdateiso8601? // 0) >= $t))) | rate
              + (if ($t | todate) > $since then {since: $t} else {} end))} end)' 2>/dev/null || echo '{}'
}

# lease_tenure -> the epoch this machine's tenure of the fleet lease began (fleet-lease tenure), when it
# holds the lease; nothing otherwise, or when its record is unread, so the holder's rate is null, never a guess.
lease_tenure() {
  local t
  t=$(fleet-lease tenure 2>/dev/null) && [[ "$t" =~ ^[0-9]+$ ]] && echo "$t"
  return 0
}

# holder_row <fails> -> the one `hosts --json`-shaped row for this machine while it holds the fleet lease: it is
# in the roster but no worker (fleet_peer_rows leaves it out), so without this row its bar line had no cap, free
# slots or note (ar-7611). Its size and free slots are the pass's headroom (units_max, its live units plus the ones its
# memory and the pace target leave, and slots_free, as fleet-assess run_units reads the holder's size), why is the gate that held the pass
# (headroom `held`), and when that held nothing, the hold this machine's own pace puts on local starts ('starts here
# held: <machine_why>', with '; workers take them' while a worker is open, remote_open; and when that is empty too and
# no run unit is free, 'memory room full: <live> run units of <units_max> (this machine's memory: <room_why>)', ar-8387), boot this machine's btime,
# probed when that why was read (headroom's mtime for its held, which a kick does not rewrite; now for machine_why);
# each null or empty when unread. Nothing on a machine that does not hold the lease. machine_why is read once per
# hosts_write, only when headroom held is empty, so an empty machine_why leaves why as it was: headroom held, or empty.
holder_row() {
  local hr boot why mw at=''
  fleet-lease held >/dev/null 2>&1 || return 0
  hr=$(headroom_last)
  [ "$hr" = null ] || at=$(stat -c %Y "$HEADROOM" 2>/dev/null)
  boot=$(awk '/^btime/ {print $2}' /proc/stat 2>/dev/null)
  why=$(jq -r '.held // ""' <<<"$hr")
  if [ -z "$why" ]; then
    mw=$(machine_why)
    [ -z "$mw" ] || { why="starts here held: $mw$(remote_open && echo '; workers take them')"; at=$EPOCHSECONDS; }
  fi
  # Full with nothing held: a worker is open, so the pass's gate named no hold, yet this machine takes no start of its own.
  if [ -z "$why" ]; then
    why=$(jq -r 'def n: .live_runs? | if type == "number" then . else null end;
      if (.slots_free? | type) == "number" and .slots_free <= 0 and (.units_max? | type) == "number" then
        ((.max_live? | type) == "number" and .units_max < .max_live) as $mem
        | (if $mem then "memory room full" else "run units full" end) as $lead
        | (if n == null then "\($lead): the \(.units_max) run units are used"
           elif n >= .units_max then "\($lead): \(n) run units of \(.units_max)"
           else "\($lead): \(n) run units and the sessions waiting on the human of \(.units_max)" end)
          + (if $mem and (.room_why // "") != "" then " (this machine'"'"'s memory: \(.room_why))" else "" end)
      else "" end' <<<"$hr")
    [ -z "$why" ] || ! remote_open || why+='; workers take them'
  fi
  # bounded: hr is one headroom record, fl one fails count per fleet machine
  jq -cn --arg name "$FLEET_HOST" --argjson hr "$hr" --arg b "$boot" --arg w "$why" --arg at "$at" --arg al "$(host_alerts "$FLEET_HOST")" --argjson fl "$1" '
    def num: if type == "number" then . else null end;
    {name: $name, holder: true, max_live: ($hr.units_max? // $hr.max_live? | num), free: ($hr.slots_free? | num | if . == null then null elif . < 0 then 0 else . end),
     why: $w, boot: ($b | tonumber? // null), probed: ($at | tonumber? // null), alerts: ($al | split("\n") | map(select(. != ""))), fails: ($fl[$name] // null)}'
}

# hosts_write -- the workers as `hosts --json` reads them, then this machine while it holds the lease (holder_row), one
# JSON array in HOSTS_SNAP, beside the candidates snapshot: hub-core's bar reads each machine's max_live and free
# slots from it (hub_core::bar, its `hosts`), so no view runs ssh. A pass writes it right after its probe (cmd_run)
# and again at its end, from the probe and headroom: a worker neither probed has a null free. A kick that probed
# writes it too, beside a pass as well (cmd_kick), so a worker's reason is as old as the newest probe, each row's
# `probed`, never the last pass that reached its end (ar-7915, ar-8793). With --kick each row's fails is the last
# snapshot's, which only a pass's first write re-reads: a fresh one is a week of done items on every kick.
# Written whole or not at all: worker rows that do not build leave the last one, whose age the bar names. A holder row
# that does not build is left out and said, so it never holds back the workers' rows.
hosts_write() {
  local rows fails own
  fleet_hosts >/dev/null
  mkdir -p "${HOSTS_SNAP%/*}"
  if [ "${1:-}" = --kick ]; then fails=$(jq -c 'map(select(.name | type == "string") | {key: .name, value: .fails}) | from_entries' "$HOSTS_SNAP" 2>/dev/null)
  else fails=$(host_fails "$FLEET_HOST" "$(lease_tenure)"); fi
  jq -e 'type == "object"' <<<"$fails" >/dev/null 2>&1 || fails='{}'
  own=$(holder_row "$fails") || { own=''; say "hosts snapshot: this machine's own row did not build, so it is left out"; }
  if rows=$(host_rows '' "$fails") && rows+=${own:+$'\n'$own} && jq -cs . <<<"$rows" > "$HOSTS_SNAP.$$" 2>/dev/null; then mv -f "$HOSTS_SNAP.$$" "$HOSTS_SNAP"; return 0; fi
  rm -f "$HOSTS_SNAP.$$"; say "hosts snapshot: the rows did not build, the last one is left as it was"; return 1
}

# hosts_probe_write -- the pass's write of the hosts snapshot right after its probe (cmd_run). Written only at the
# pass's end, a pass the unit killed at its RuntimeMaxSec or still in its judge wrote none, and the bar dropped every
# worker's slot for an hour (2026-12-10, ar-8793). Its holder row is the last pass's headroom until the end write. The
# snapshot's mtime goes to $HOSTS_SNAP.pass, which tells the end write whether a kick wrote since.
hosts_probe_write() {
  rm -f "$HOSTS_SNAP.pass"
  hosts_write && stat -c %.9Y "$HOSTS_SNAP" > "$HOSTS_SNAP.pass" 2>/dev/null
}

# hosts_end_write -- the pass's end write of the hosts snapshot (main): this pass's headroom in the holder row and the
# starts' slots taken, on the failure rates its probe write read (hosts_probe_write). Left when a kick beside the pass
# wrote since: its probe is newer, and this one would put the pass's older reasons back (ar-8793). A pass whose probe
# write did not land writes it whole.
hosts_end_write() {
  local at; at=$(cat "$HOSTS_SNAP.pass" 2>/dev/null) || at=; rm -f "$HOSTS_SNAP.pass"
  [ -z "$at" ] || [ "$(stat -c %.9Y "$HOSTS_SNAP" 2>/dev/null)" = "$at" ] || return 0
  hosts_write ${at:+--kick}
}

# cmd_hosts [--json] [--live] -- who holds the fleet lease (fleet-lease status), then each worker in the
# roster, as a pass would read it now. The workers' rows are the newest probe's (HOSTS_SNAP) while it is younger than
# DISPATCH_KEPT_MIN: a read now probes every worker, 66 s on the lease holder at load 30 (2026-12-08, ar-7988). That
# kept read has no lease status, holder room, stuck count (the pass runs no ssh for it) or unplaceable items; --live
# reads now.
cmd_hosts() {
  local a json='' live='' rows queue room
  for a in "$@"; do case $a in --json) json=1 ;; --live) live=1 ;; esac; done
  if [ -z "$live" ] && rows=$(kept_read "$HOSTS_SNAP" "$DISPATCH_KEPT_MIN" '.[] | select(.holder != true)'); then
    if [ -n "$json" ]; then [ -z "$rows" ] || printf '%s\n' "$rows"; return 0; fi
    [ -n "$rows" ] && hosts_text <<<"$rows" || say "no fleet workers in the last snapshot"
    kept_said "$HOSTS_SNAP" ', with the lease status, stuck starts and the queued items no worker can take'
    return 0
  fi
  fleet_roster_fetch
  fleet_hosts >/dev/null
  [ -n "$json" ] || fleet-lease status 2>&1
  [ -n "$json" ] || ! fleet-lease held >/dev/null 2>&1 || { room=$(holder_room)
    say "$FLEET_HOST holds the lease; its memory has room for ${room%% *} more session(s) of its own (${room#* }); the rest place on the workers"; }
  probe_hosts
  queue=$(active_items)
  rows=$(host_rows "$queue")
  [ -n "$rows" ] || { [ -n "$json" ] || say "no fleet workers in $(fleet_inventory || echo the inventory)"; return 0; }
  if [ -n "$json" ]; then printf '%s\n' "$rows"
  else hosts_text <<<"$rows"; unplaced <<<"$queue"; fi
}

# hosts_text -> host_rows' JSON lines on stdin as one line a worker
hosts_text() {
  jq -r '"\(.name)\t\(.dest)\t\(if .place then "placed" else "not placed" end)\t\(.free // "-")/\(.max_live // "-") free\t\(if .why != "" then .why elif (.room_why // "") == "" then "open" else "open; \(.room_why)" end)\(if (.stuck // 0) > 0 then "; \(.stuck) stuck at start (no transcript past the reap grace)" else "" end)\(if .kit != [] then "; has \(.kit | join(", "))" else "" end)\(if .harness_ready != [] then "; runs \(.harness_ready | join(", "))" else "" end)\(if .harness_why != "" then "; cannot run \(.harness_why)" else "" end)\(if (.missing // []) != [] then "; no checkout of \(.missing | join(", "))" else "" end)\(if (.booked_why // "") != "" then "; \(.booked_why), so its room is the whole-machine check" elif (.booked.cpu // 0) > 0 or (.booked.mem_kb // 0) > 0 then "; its k3s pods book \(.booked.cpu) cores and \(.booked.mem_kb / 1048576 * 10 | round / 10) GiB" else "" end)"'
}

# unplaced_lacking <roster json array> <dir> -> the workers listing <dir> that have no checkout of it, when every
# worker listing it lacks one (a lone one with a checkout takes the item, so another cause holds it); else nothing.
unplaced_lacking() {
  local w n=0 lack=''
  while IFS= read -r w; do
    n=$((n + 1))
    if host_lacks_clone "$w" "$2"; then lack+="$w "; fi
  done < <(jq -r --arg d "$2" '.[] | select(.repos | index($d)) | .name' <<<"$1")
  [ "$n" -gt 0 ] && [ "$(wc -w <<<"$lack")" -eq "$n" ] && printf '%s' "$lack"
  return 0
}

# unplaced_ghwf <roster json array> <dir> -> exit 0 when a worker listing <dir> has ghwf in its kit (its gh token holds the workflow scope)
unplaced_ghwf() {
  local w
  while IFS= read -r w; do
    host_has "${HOST_KIT[$w]:-}" ghwf && return 0
  done < <(jq -r --arg d "$2" '.[] | select(.repos | index($d)) | .name' <<<"$1")
  return 1
}

# unplaced -> one line per project and reason for the queued items no worker could take on
# any pass (host_takers names none), so a gap in the workers' standard repo list (home-config
# fleet_workers fleet_repos, fleet_repos_extra) or a harness no worker runs shows here. A worker that is merely busy
# still takes the item later, so capacity is not a reason. stdin: the active queue as
# `agent-queue list --json`. After probe_hosts, which host_takers reads.
unplaced() {
  local it agent dir why roster lacks
  local HOST_AGENT_IT='' HOST_AGENT_IS='' ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 ACCT_RC=0
  roster=$(fleet_peer_rows | jq -sc .)
  acct_room || ACCT_RC=$?   # once for every item's route (host_agent), as a pick reads it
  while IFS= read -r it; do
    HOST_AGENT_IT='' HOST_AGENT_IS=$(host_agent "$it"); HOST_AGENT_IT=$it
    agent=$HOST_AGENT_IS; [ -n "$agent" ] || continue
    [ -z "$(host_takers "$it")" ] || continue
    dir=$(project_repo_path "$(jq -r .project <<<"$it")"); [ -n "$dir" ] || continue
    if ! jq -e --arg d "$dir" 'any(.[]; .repos | index($d))' <<<"$roster" >/dev/null; then
      why="no worker clones $dir"
    elif lacks=$(unplaced_lacking "$roster" "$dir") && [ -n "$lacks" ]; then
      why="${lacks}lists $dir but has no checkout there (its probe); run the fleet-worker play"
    elif dispatch_store item-tag needs:workflow-scope <<<"$it" && ! unplaced_ghwf "$roster" "$dir"; then
      why="held for the workflow scope (needs:workflow-scope): no worker lists ghwf in its kit; run gh auth refresh -s workflow on a worker that takes $(jq -r .project <<<"$it")"
    else
      why="no worker runs $agent ready"
    fi
    printf '%s\t%s\n' "$(jq -r .project <<<"$it")" "$why"
  done < <(jq -c 'select(.state == "queued")' 2>/dev/null) |
    sort | uniq -c | while read -r n rest; do
      printf 'unplaceable: %s, %s queued item%s: %s\n' "${rest%%$'\t'*}" "$n" "$([ "$n" = 1 ] || echo s)" "${rest#*$'\t'}"
    done
}

# host_btime <host> -> the boot time (btime in /proc/stat, an epoch) that fleet worker gave host_lost's probe this
# reap; nothing, rc 1, for no host, or one that did not answer or gave none (macOS has no /proc). Ask host_lost first.
host_btime() { [[ -n ${1:-} && ${REAP_HOST[$1]:-} =~ ^0\ ([0-9]+)$ ]] && echo "${BASH_REMATCH[1]}"; }

# host_live_mark <slug> <host> -- a reap read the item's run live on its worker (booted_since reads the mark's
# mtime); only a worker that gave its boot time is marked, as only its boot is compared.
host_live_mark() { [ -z "$(host_btime "$2")" ] || { mkdir -p "$DIR/host-live" && : > "$DIR/host-live/$1"; }; }

# host_session_live <slug> <tmux session> <server> [host] -- session_live, and a live read on a worker that gave its
# boot time marks the run (host_live_mark). The worker is asked first (host_lost): session_live reads one that does
# not answer as live, and a mark stamped as a rebooted worker comes up would postdate the boot and hide it.
host_session_live() {
  local rc=0
  [ -z "${4:-}" ] || host_lost "$4" || :
  session_live "$2" "$3" "${4:-}" || rc=$?
  [ "$rc" != 0 ] || host_live_mark "$1" "${4:-}"
  return "$rc"
}

# booted_since <host> <slug> <started> -- exit 0 when that fleet worker booted after the item's run started and no
# reap has read the run live since (host_live_mark): the run died with the machine, and a worker that answers again
# after a reboot reads its sessions as gone, as runs that ended would. A worker that gave no boot time, or a start
# that is empty or does not parse, is no witness. The mark keeps a run a restore reopened after the boot (its started: is the
# old one) from reading as lost when it ends. hp-victus froze and was power-cycled on 2026-12-10, and reap closed
# about 11 of its items failed stopped (ar-8935).
booted_since() {
  local b s
  [ -n "$3" ] && b=$(host_btime "$1") && s=$(date -d "$3" +%s 2>/dev/null) && [ "$s" -lt "$b" ] || return 1
  [ "$(stat -c %Y "$DIR/host-live/$2" 2>/dev/null || echo 0)" -lt "$b" ]
}

# oom_killed <host> <slug> <started> -- exit 0 when an OOM kill ended the item's agent scope on that fleet worker since
# the run started: systemd-oomd ("systemd-oomd killed N process(es) in this unit.") or the kernel ("Failed with result
# 'oom-kill'") killed the session for the host's memory, and the run did nothing wrong. An oomd kill of a tmux pane
# scope logs only the first line, so either line is a witness (ar-9137 on razer-laptop, 2026-12-12; ar-9368).
# claude-acct names the scope agent-<project>-<item>-<pid>.scope, each part systemd-escaped
# (fleet acct/launch.rs unit_part: ar-8589 is ar\x2d8589), so the glob finds the item's scopes on the worker. A
# worker that does not answer, or a start that does not parse, is no witness. Reap reads it only for a gone item.
# hp-victus's oomd killed ar-8589's whole scope at 06:31Z on 2026-12-11 under memory pressure on its 9G slice, and
# reap closed it failed stopped (ar-9026).
# The journal is read whole into a variable, not piped into grep -q: the oomd line comes before the scope's last lines,
# so grep -q exits early and pipefail reads the writer's SIGPIPE as no match.
oom_killed() {
  local s u j
  [ -n "$1" ] && [ -n "$3" ] && s=$(date -d "$3" +%s 2>/dev/null) && u=$(systemd-escape -- "$2" 2>/dev/null) || return 1
  j=$(fleet_host_run "$1" journalctl --user -u "agent-*-$u-*.scope" --since "@$s" -q -o cat --no-pager 2>/dev/null)
  grep -qE "Failed with result .oom-kill.|systemd-oomd killed [1-9][0-9]* process" <<<"$j"
}

# host_down <host> <slug> <started> -- exit 0 when the item's run went with its fleet worker: lost (host_lost),
# rebooted since the run started (booted_since), or its scope OOM-killed (oom_killed). An item with no host has no worker to lose.
host_down() { [ -n "$1" ] && { host_lost "$1" || booted_since "$1" "$2" "$3" || oom_killed "$1" "$2" "$3"; }; }

# lost_why <host> <slug> <started> -> how settle_item says a run host_down took went, tab-separated: the reap event's
# cause, the console's words and the note's. In host_down's order, so the last case needs no second journal read.
lost_why() {
  [ -n "$1" ] || return 0
  if host_lost "$1"; then
    printf '%s\t%s\t%s\n' "host $1 lost" "its host $1 is lost" "lost with its host $1, unanswered for ${DISPATCH_HOST_DEAD}s"
  elif booted_since "$1" "$2" "$3"; then
    printf '%s\t%s\t%s\n' "host $1 lost to a reboot" "its host $1 is lost to a reboot" \
      "lost with its host $1, which booted at $(date -ud "@$(host_btime "$1")" +%FT%TZ) after the run started"
  else
    printf '%s\t%s\t%s\n' "oom-killed on $1" "oom-killed on $1" "oom-killed on $1: an OOM kill ended its agent scope"
  fi
}

# peer_lost <host> -- exit 0 when a second lease home (fleet-lease homes, this machine and <host> skipped) answers
# that it cannot reach that fleet worker either (its own fleet-host-run there exits 255): only then does host_lost
# read the worker as lost. The first home that answers decides. One that reaches the worker means the fault is this
# machine's own link to it, so its live items stay: ctl-hel1 holding the lease could not resolve the workstation's
# house-only .lan name, and its reap would have re-queued every live workstation item to run twice (2026-12-17,
# ar-10186). A home whose own miss is a fault on its side (fleet_ssh_why rc 0: it does not resolve the worker's house-only
# name either, as a second cloud home would not) or whose roster lacks the worker is no witness. With no witness,
# nothing is re-queued: an item held running until one answers costs less than a live one run twice.
peer_lost() {
  local p out
  for p in $(fleet-lease homes 2>/dev/null); do
    [ "$p" != "$FLEET_HOST" ] && [ "$p" != "$1" ] || continue
    # shellcheck disable=SC2016 # $1 is the peer's shell's; its ssh's stderr comes back for fleet_ssh_why
    out=$(fleet_host_run "$p" bash -c 'fleet-host-run "$1" true 2>&1 >/dev/null; echo "reach $?"' peer-reach "$1" 2>/dev/null) || :
    case ${out##*$'\n'} in
      'reach 255')
        if fleet_ssh_why "$1" "$out" >/dev/null || [[ $out == *"is not in "* ]]; then continue; fi
        logline "reap: fleet worker $1 does not answer $p either"; return 0 ;;
      'reach 12'[67]) ;;   # no fleet-host-run there: no witness
      'reach '[0-9]*)
        logline "reap: fleet worker $1 has not answered here for ${DISPATCH_HOST_DEAD}s but answers $p, so this machine's link to it is the fault (fleet-node ready names it): its items stay"
        return 1 ;;
    esac
  done
  logline "reap: fleet worker $1 has not answered for ${DISPATCH_HOST_DEAD}s, and no other lease home answered to confirm it is down: its items stay"
  return 1
}
