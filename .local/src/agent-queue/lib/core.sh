# shellcheck shell=bash
# agent-queue lib/core.sh: Small helpers every verb shares: die, the calls into the Rust store core (aq_store: lock, find_item, latest_done, state_of, move_to), the caller's session, account and host identity (hand_start, hand_host), the item frontmatter and row readers (fm_body, item_row, item_event, mark_row), slugs, priority ranks, the memo cache and project resolution.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

die() { echo "agent-queue: $*" >&2; exit 1; }

# The store core is Rust: `agent-queue store <op>` (the fleet crate's src/queue/), which these wrappers
# call with the queue's dir, lock wait, miss log and the pids a miss line names. A write's lock is the
# binary's flock on this shell's fd 8: an flock belongs to the open file description, so it is held
# here once the binary exits, as util-linux `flock -w N 8` held it before (lock.rs).
aq_store() {
  local op="$1"
  shift
  "$AQ_BIN/agent-queue" store "$op" --dir "$AQ_DIR" --wait "$LOCK_WAIT" --miss-log "$AQ_LOCK_MISS_LOG" \
    --proc-locks "$AQ_PROC_LOCKS" --cmd-pid "$$" --caller-pid "$PPID" "$@"
}

# store_rc <exit> -- a store op's exit 1 is its own no (no such item); LOCK_BUSY a lock that stayed busy
# (its miss line is written). Any other exit, a slug in two active files first (item_write_ok's why),
# stops the whole command, from inside a $(...) too (AQ_TWIN_SIG), so no caller reads either copy as
# the item; the op said why on stderr.
store_rc() {
  case "$1" in
    1) return 1 ;;
    "$LOCK_BUSY") exit "$LOCK_BUSY" ;;
  esac
  [ "$BASHPID" = "$$" ] || kill -s "$AQ_TWIN_SIG" "$$"
  exit 1
}

# Mutations take one lock, so the web page, the shepherd and the dispatcher never interleave.
# The wait is a timeout guard, not a delay: a writer holds it for milliseconds.
# AQ_HELD names the lock this process holds (excl or shared), so a read under it takes no second one.
lock() {
  mkdir -p "$AQ_DIR" || die "cannot create $AQ_DIR"
  take_lock
  AQ_HELD=excl
}

# Reads share the lock, so a list never sees an item a writer is moving between active states. done/ is read after
# the lock is let go (items_json): an item reopened in that gap is in neither list, and its `after:` dependents
# read its older done status; dispatch re-checks a start under the exclusive lock.
lock_read() {
  [ -d "$AQ_DIR" ] || return 0
  take_lock --shared
  AQ_HELD=shared
}

# take_lock [--shared]: the gate, then .lock on fd 8, each within LOCK_WAIT (the entry's LOCK_BUSY says why).
take_lock() {
  exec 8> "$AQ_DIR/.lock" || die "cannot open the queue lock in $AQ_DIR"
  aq_store lock --fd 8 "$@" || {
    local rc=$?
    exec 8>&-
    store_rc "$rc" || die "the queue lock in $AQ_DIR was not taken"
  }
}

# unlock -- let the lock go. A shared one is let go once the item files are read (items_json,
# item_json): what a listing derives from them (holds, order, sizes) asks gh, rbw, asks and notes for
# seconds, and a writer gives up after LOCK_WAIT (ar-2427).
unlock() {
  exec 8>&-
  AQ_HELD=""
}

unlock_read() { [ "${AQ_HELD-}" != shared ] || unlock; }

# item_write_ok <file> -- an item write is made with the queue lock held exclusively by this process;
# anything else dies, naming the calls that got here. The path is the caller's to find under that lock,
# and a rewrite of a file gone meanwhile writes nothing (fm_set, header_del). Why: on
# 2026-11-29 a rewrite of P0's queued file that ran while a start moved it renamed its copy back as
# queued/, beside the running one, and every set and claim after went to that copy (plan
# cheerful-stardust P12). fm_set (FM_GUARD), header_del, move_to and retask's rewrite call it; add writes a new file under the lock it takes.
item_write_ok() {
  [ "${AQ_HELD-}" = excl ] || die "$1 was to be written without the queue lock (${FUNCNAME[*]:1}): nothing was written"
}

# find_item <slug> [any] -> the active item with that slug; `any` falls back to the latest finished
# one, so `show` and `set` reach a done item. A slug with more than one active file is one item written
# twice: store_rc stops the command. With no lock held, the op looks again under the shared lock before
# it calls two copies twins, since a move renames a file from one state to another (store.rs).
find_item() { aq_store find "$1" ${2:+"$2"} ${AQ_HELD:+--held} || store_rc $?; }

# latest_done <slug> -> the most recently finished item with this slug (by finished, then mtime, then
# path), empty when there is none. newest_done -> of the done item files on stdin, one a line, the one
# finished last.
latest_done() { aq_store latest-done "$1" || store_rc $? || return 0; }
newest_done() { aq_store newest-done || store_rc $? || return 0; }

# done_status <slug> -> the status of the most recent finished item with this slug; exit 1 when none.
done_status() { aq_store done-status "$1" || store_rc $?; }

state_of() { aq_store state "$1" || store_rc $?; }  # file -> its state, from its path
items_in() { aq_store items "$1" || store_rc $?; }  # state-dir -> item files, oldest first

# move_to <file> <state> -> the new path. done/ is dated by today, and a name already there (the same
# slug finished twice in a day) gets a numeric suffix; queue_index done reads the slug back from it.
move_to() {
  item_write_ok "$1"
  aq_store move "$1" "$2" || store_rc $?
}

# The caller's own session as an item records it: <tmux server>:<session>, the shape reap reads.
own_session() {
  [ -n "${TMUX:-}" ] || return 1
  local name
  name="$(tmux display-message -p '#{session_name}' 2>/dev/null)"
  [ -n "$name" ] || return 1
  printf '%s:%s\n' "$(basename "${TMUX%%,*}")" "$name"
}

# The Claude session id of the caller, which every reader of a session (outcomes, fleet-bench,
# day-log, Langfuse) keys on. Claude Code exports it to every command it runs.
claude_sid() { [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] && printf '%s\n' "$CLAUDE_CODE_SESSION_ID"; }

# The caller's Claude account as fleet-dispatch start records it: its name in the accounts file
# (name_of, .local/lib/accounts.sh). fleet-bench sources puts a landed item on a source by its `account:`, and a hand
# session's outcome row, the other way to one, lands only when the session ends.
# shellcheck source=../../../lib/accounts.sh
. "$SPLIT_BIN/../lib/accounts.sh"
claude_account() { name_of "${CLAUDE_CONFIG_DIR:-}"; }

# The caller's worktree session (`<repo>-agent-N`) on any world, else nothing, so a hand start on
# hub or work records itself as it does on lab. An item's session is what cancel and the reap act
# on, so a checkout session (hub:dotfiles, hub:tools: one session, many conversations) never
# lends itself to one, declared or not.
agent_session() {
  local own
  own="$(own_session)" || return 1
  case "${own#*:}" in *-agent-[0-9]*) ;; *) return 1 ;; esac
  printf '%s\n' "$own"
}

# qualified <session> -- `session:` is always <server>:<session>; a bare name is on the agent world.
qualified() {
  local world
  case "$1" in '' | *:*) printf '%s\n' "$1"; return ;; esac
  world="$(tmux-world agents)"
  [ -n "$world" ] || die "no world declares @agents: give the session as <server>:$1"
  printf '%s:%s\n' "$world" "$1"
}

# The caller's own window id (@N), which cancel closes: a hand-started item runs in a window of
# a session it did not make, so the session is never its to close.
own_window() {
  [ -n "${TMUX:-}" ] || return 1
  tmux display-message -p ${TMUX_PANE:+-t "$TMUX_PANE"} '#{window_id}' 2>/dev/null
}

# hand_start -- "<session>\t<window>" a session that starts an item itself (add --running, its own
# claim) records on it; nothing outside a worktree session.
hand_start() {
  local session window
  session="$(agent_session)" || return 0
  window="$(own_window)" || window=''
  printf '%s\t%s\n' "$session" "$window"
}

# this_host -> this machine's fleet name, as fleet-hosts.sh reads it.
this_host() { printf '%s\n' "${FLEET_HOST:-$(uname -n | cut -d. -f1)}"; }

# hand_host -> this machine's fleet name when it is a fleet worker (in the roster) and not the lease holder;
# else nothing. The item's run is on this machine, in a tmux session hand_start records or only as the Claude
# ids it claims (a hub window, the main checkout), and the holder's fleet-dispatch reap reads an item with no
# `host:` as its own: a live session on a worker read as gone and its item failed (ar-5957, ar-2000-prom-zsh
# 2026-11-23), and one with no tmux session was read by the holder's own agent-panel and processes, so
# razer-laptop settled four live workstation sessions on 2026-12-07 and started a second session on one
# (ar-4935 P3). `fleet-lease held` exit 1 (another machine holds it, or this one never may) says non-holder;
# 2, no holder known, records none. The roster test keeps a host the reap cannot reach (one not in the
# roster) off the item, since reap reads an unlisted host as a gone session.
hand_host() {
  local rc=0 me
  fleet-lease held >/dev/null 2>&1 || rc=$?
  [ "$rc" = 1 ] || return 0
  me="$(this_host)"
  # shellcheck source=../lib/fleet-hosts.sh
  declare -F fleet_host >/dev/null || . "${FLEET_HOSTS_LIB:-$AQ_BIN/../lib/fleet-hosts.sh}"
  fleet_host "$me" >/dev/null 2>&1 || return 0
  printf '%s\n' "$me"
}

# --- the file format ---
# `key: value` lines, a `---` line, then the task as typed.
# fm_get and fm_set are frontmatter.sh's. fm_body reads the file by redirect for the same reason (ar-3455).
fm_body() { awk 'f { print } $0 == "---" { f = 1 }' 2>/dev/null <"$1"; }

# item_row <file> -> the "<board>:<key>" of the row the item works, as ITEM_JQ reads `row`: its
# `row:`, else the board row it was promoted from (`from: board:`), else nothing. Every reader of an
# item file's row goes through it, so a promoted item (`from: board:`, a promote's add by dispatch or
# by the human's `fleet-dispatch start`/`promote`) marks and closes its row like a `row:` one.
item_row() {
  local row
  row="$(fm_get "$1" row)"
  [ -n "$row" ] || case "$(fm_get "$1" from)" in board:*) row="$(fm_get "$1" from)" row="${row#board:}" ;; esac
  printf '%s' "$row"
}

# item_event <action> <file> [record flags...] -> the item's write on the chain log (stage queue),
# naming the item, its project, its row's key (item_row), its PR and merge commit.
item_event() {
  local action=$1 f=$2 row title to="" i
  shift 2
  # One wake for the fleet-dispatch kick (dispatch_wake) on the two transitions an event should act on:
  # an item queued (an add) and an item closed (its slot is free). An item started, set or claimed
  # is no event, so a kick's own starts never wake the next kick.
  local -a rec=("$@")
  for ((i = 0; i + 1 < ${#rec[@]}; i++)); do [ "${rec[i]}" = --to ] && to=${rec[i + 1]}; done
  case "$action:$to" in item-added:queued | *:done) dispatch_wake "$action $(fm_get "$f" slug)" ;; esac
  row="$(item_row "$f")" title="$(fm_get "$f" title)"
  chain_event queue "$action" "$(fm_get "$f" project)" "${title:-$(fm_body "$f" | awk 'NR==1')}" \
    --item "$(fm_get "$f" slug)" --id "${row:+${row#*:}}" --pr "$(fm_get "$f" pr)" \
    --sha "$(fm_get "$f" merged)" "$@"
}

# An explicit --slug is a join key a caller looks up by, so it is cut only at a filename-safe length.
AQ_SLUG_MAX=200

# slugify <text> [max]: text as a slug, cut to max characters (default 40, the cap on a slug derived from
# a title). add passes AQ_SLUG_MAX for an explicit --slug: a name a caller computes (fleet-dispatch
# validate's validate-<item>-<head8>, which agent-land stores on the author item) must come back whole.
slugify() {
  printf '%s' "${1%%$'\n'*}" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9' '-' | tr -s '-' \
    | sed 's/^-//; s/-$//' | cut -c1-"${2:-40}" | sed 's/-$//'
}

# memo <key> <cmd...> -> sets MEMO_V to the command's output, cached in LIST_MEMO when the caller
# (items_json) set LIST_MEMO_ON: a cache that lives for one listing, so a listing asks each project's
# weight once (weight_of; the holds have their own, src/queue/hold.rs). Without one it just runs the
# command. Sets a variable, not stdout, so the cache survives the call. 8>&-: a command run under the
# queue lock must not hold the lock's fd, or a daemon it starts holds the lock for its whole life
# (2026-11-16, rbw-agent after a boot).
memo() {
  local k="$1"; shift
  if [ -z "${LIST_MEMO_ON-}" ]; then MEMO_V="$("$@" 8>&-)"; return; fi
  [ -n "${LIST_MEMO[$k]+x}" ] || LIST_MEMO[$k]="$("$@" 8>&-)"
  MEMO_V="${LIST_MEMO[$k]}"
}

# since_day <value> -> the local day a --since names: YYYY-MM-DD as given, Nd or N that many days
# ago (up to 4 digits: date reads a longer run, like 20261114, as a time of day); anything else
# dies. list_files compares days as strings, so an unparsed `7d` sorted after every day and read
# no done item: stats said done_24h 0 against 274 (ar-2430).
since_day() {
  if [[ "$1" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] && date -d "$1" +%F >/dev/null 2>&1; then
    printf '%s\n' "$1"
  elif [[ "$1" =~ ^([0-9]{1,4})d?$ ]]; then
    date -d "$((10#${BASH_REMATCH[1]})) days ago" +%F || die "--since $1: date could not count back"
  else
    die "--since is a day (YYYY-MM-DD) or days back (7d or 7), not '$1'"
  fi
}

# header_del <file> <key>... -> drop those header fields in place, atomically.
header_del() {
  local f="$1" tmp; shift
  item_write_ok "$f"
  tmp="$(mktemp "$(dirname "$f")/.del.XXXXXX")" || die "cannot write in $(dirname "$f")"
  awk -v ks="$*" '
    BEGIN { n = split(ks, k, " ") }
    !done && $0 == "---" { done = 1 }
    !done { for (i = 1; i <= n; i++) if (index($0, k[i] ":") == 1) next }
    { print }' "$f" > "$tmp" && mv -- "$tmp" "$f"
}

# project_resolve <name> -> the project an item is filed under, or nothing when dispatch could not
# start it: another spelling becomes its project (project_lookup; an unknown name stays as given), a repo key with an `owner` in
# the registry becomes that lab project (dotfiles has no sheet; its work counts on agent-runtime's),
# and the project must reach a checkout through the registry (project-name.sh's project_repo_path).
# A game inside a repo is runnable; a notes-only project is not. With no map there is nothing to ask.
project_resolve() {
  [ -f "$AQ_MAP" ] || { printf '%s\n' "$1"; return 0; }
  local name owner
  name="$(project_lookup "$1")" || name="$1"
  owner="$(project_field "$name" owner)"
  name="${owner:-$name}"
  [ -n "$name" ] && [ -n "$(project_repo_path "$name")" ] && printf '%s\n' "$name"
}

project_of_cwd() {
  local top
  top="$(main_checkout .)" || return 0
  [ -f "$AQ_MAP" ] && jq -r --arg r "$top" '.paths[$r] // empty' "$AQ_MAP" 2>/dev/null
}

# aq_project_board <project> -> "<board><TAB><profile><TAB><row code>" of the lab sheet the project's rows
# go on: the project its `owner` names (dotfiles: its work counts on agent-runtime), else its `board`
# (dotfiles-private -> agent-runtime), else its own, the order project_board in project-name.sh uses (named apart: the same name would let that file replace this one).
# Profile and code are empty when that board has no sheet.
aq_project_board() {
  jq -r --arg p "$1" '((.trackers[$p] | objects | (.owner // .board)) // $p) as $b
    | (.trackers[$b] | objects) // {} | [$b, .lab // "", .code // ""] | @tsv' "$AQ_MAP" 2>/dev/null
}

# add_writes_work <add args...> -> exit 0 when the add would file work: anything but a --running
# record or a plan --dry-run/--check, read from the args before any `--`. The guards below read raw add
# args and the project map through project-name.sh, so they stay bash until cmd_add is native (P66).
add_writes_work() {
  local a
  for a in "$@"; do
    case "$a" in --) break ;; --running | --dry-run | --check) return 1 ;; esac
  done
  return 0
}

# work_machine_guard <add args...> -- a work machine queues nothing: no dispatcher runs there and
# home runners never take work, so an item filed there never starts (project_work_machine).
work_machine_guard() {
  add_writes_work "$@" && project_work_machine || return 0
  die "this is a work machine ($PROJECT_MACHINE_PROFILE): no dispatcher runs here and home runners never take work. Put the follow-up in the project's tracker (ticket), or work it in this session"
}

# client_guard <add args...> -- a client's work project (its tracker names a `client`) is hidden on every
# machine but that client's (project_visible), and no add here files work for one: a sweep of stale plans
# re-queued a client repo's plan on the personal box, and its run pushed and admin-merged a PR in the
# client's repo overnight (ar-6083). A --running record is a hand session's own record and passes.
client_guard() {
  add_writes_work "$@" || return 0
  local project="" key
  while [ $# -gt 0 ]; do
    case "$1" in --) break ;; --project) project="${2-}"; shift 2 || break ;; *) shift ;; esac
  done
  [ -n "$project" ] || project="$(project_of_cwd)"
  [ -n "$project" ] || return 0
  key="$(project_lookup "$project")" || key="$project"
  client_refuse "$key"
}

client_refuse() {
  project_visible "$1" && return 0
  die "$1 is a client's work project, hidden on this machine ($PROJECT_MACHINE_PROFILE): no agent here queues or runs work in it. Work it on that client's machine, or by hand"
}

# client_set_guard <set args...> -- `set <slug> project=<p>` moves an item into a project: refused for a
# client's project as an add is (client_guard).
client_set_guard() {
  local a key
  for a in "$@"; do
    case "$a" in project=?*) key="$(project_lookup "${a#project=}")" || key="${a#project=}"; client_refuse "$key" ;; esac
  done
}

# bare_words < text -> each line without markers or #tags: a row's words, as the board compares them.
bare_words() { sed -E 's/<!--[^>]*-->//g; s/(^| )#[A-Za-z][A-Za-z0-9_/:.-]*//g; s/ +/ /g; s/^ //; s/ $//'; }

# notes runs with 8>&- wherever it is called, since much of it runs under a queue lock (item_event, mark_row,
# the row edits): a board write spawns a detached lab-refresh (notes-cli lab_refresh::kick) that would hold .lock
# through an inherited fd 8 after its holder let go (take_lock, ar-5532). Defined only with notes on PATH, so
# `command -v notes` still answers for the binary.
if type -P notes >/dev/null; then notes() { command notes "$@" 8>&-; }; fi

# mark_row <file> <run|start> -- the item's board row records its queue state, through notes, the rows'
# one writer: `run` adds run:MMDD (the sweep puts the row in Now), `start` takes it off again (Next up).
# The item is the state and the row its view, so a row the write cannot reach warns and the move stands.
# Each row the item `takes:` is marked the same way (mark_takes).
mark_row() {
  local row prof flag=()
  row="$(item_row "$1")" prof="$(fm_get "$1" profile)"
  mark_takes "$1" "$2"
  [ -n "$row" ] && command -v notes >/dev/null || return 0
  case "$(fm_get "$1" lane)" in '' | agent) flag=(--agent) ;; esac
  notes ${prof:+--profile "$prof"} ptask "${row%%:*}" "${flag[@]}" "$2" "${row#*:}" >/dev/null 2>&1 ||
    echo "agent-queue: board row ${row#*:} on ${row%%:*} not marked $2: notes ${prof:+--profile $prof }ptask ${row%%:*} ${flag[*]} $2 ${row#*:}" >&2
}

# item_takes <file> -> the `<board>:<id>` of each row the item takes besides its own, one a line: the rows
# its landing closes and that no other item may work (live_owner row). Its own `row:` is never listed twice.
item_takes() {
  local t own
  own="$(item_row "$1")"
  for t in $(fm_get "$1" takes); do [ "$t" = "$own" ] || printf '%s\n' "$t"; done
}

# takes_feed <board> <id> <feed> -> "<profile><US><lane>" of the open or started row <id> on <board> in a
# `notes board --json` feed, nothing when no row matches; US is \x1f, so an empty profile keeps its place.
takes_feed() {
  jq -r --arg p "$1" --arg k "$2" 'first(.rows[]? | select(.project == $p and .id == $k and (.state == "open" or .state == "doing"))
    | [.profile // "", .lane // "agent"] | join("\u001f")) // empty' <<<"$3" 2>/dev/null
}

# takes_do <verb> <ids...> -> each taken row <board>:<id> gets `notes ptask <verb> <id>` on its own sheet and
# lane (the human sheet for a human row: no --agent), found in one `notes board --json` read. A row no longer
# open is skipped, one a write cannot reach warns, and neither stops the move: the item is the state.
takes_do() {
  local verb=$1 t feed hit prof lane flag
  shift
  [ $# -gt 0 ] && command -v notes >/dev/null || return 0
  feed="$(notes board --json 2>/dev/null)" || { echo "agent-queue: taken rows not marked $verb: notes board --json failed" >&2; return 0; }
  for t in "$@"; do
    hit="$(takes_feed "${t%%:*}" "${t#*:}" "$feed")"
    [ -n "$hit" ] || continue
    IFS=$'\x1f' read -r prof lane <<<"$hit"
    flag=()
    [ "$lane" != agent ] || flag=(--agent)
    notes ${prof:+--profile "$prof"} ptask "${t%%:*}" "${flag[@]}" "$verb" "${t#*:}" >/dev/null 2>&1 ||
      echo "agent-queue: taken row ${t#*:} on ${t%%:*} not marked $verb: notes ${prof:+--profile $prof }ptask ${t%%:*} ${flag[*]} $verb ${t#*:}" >&2
  done
}

# mark_takes <file> <run|start> -- mark_row's verb on each row the item takes.
mark_takes() {
  local -a ids
  mapfile -t ids < <(item_takes "$1")
  takes_do "$2" ${ids[@]+"${ids[@]}"}
}

# takes_resolve <ids> [<lenient>] -> the ids as `<board>:<id>`, one a line, each the one open or started row
# of that id on a board (`<board>:<id>`, or a bare `<code>-<n>` on whichever board holds it), as --row finds
# one. A word that names no such row, or two, dies naming it. With <lenient> it is left out, and only an open
# row counts, not one already started: a plan phase's rows that a landing closed or someone works.
takes_resolve() {
  local id feed p k hit
  command -v notes >/dev/null || die "--takes: no notes on PATH"
  feed="$(notes board --json 2>/dev/null)" && [ -n "$feed" ] || die "--takes: notes board --json failed, so no row is known"
  for id in $(word_list "${1//$'\n'/ }"); do
    id="${id,,}"
    [[ "$id" =~ ^([a-z0-9_-]+:)?[a-z0-9]+-[0-9]+$ ]] || die "takes names rows as <board>:<id> or <code>-<N>, not $id"
    p="" k="$id"
    [[ "$id" != *:* ]] || { p="${id%%:*}" k="${id#*:}"; }
    hit="$(jq -r --arg p "$p" --arg k "$k" --arg d "${2:-}" '[.rows[]? | select(.id == $k and (.state == "open" or (.state == "doing" and $d == "")) and ($p == "" or .project == $p)) | .project]
      | unique | if length == 1 then .[0] else "" end' <<<"$feed" 2>/dev/null)"
    if [ -z "$hit" ]; then
      [ -n "${2:-}" ] || die "takes $id: not one open row on any board${p:+ (on $p)}"
      continue
    fi
    printf '%s:%s\n' "$hit" "$k"
  done
}

# word_list <value> -> a comma or space list as one line of words split by single spaces, each once:
# the form `tags:` and `after:` store.
word_list() {
  printf '%s' "$1" | tr ',' ' ' | awk '{ for (i = 1; i <= NF; i++) if (!seen[$i]++) o = o (o == "" ? "" : " ") $i } END { print o }'
}

# pr_list <value> -> word_list with each forge PR URL (https://<host>/<owner>/<repo>/pull/<n>, or Forgejo's
# /pulls/<n>) written <owner>/<repo>#<n>, the one form `pr:` and `open_pr:` store: front_sync, agent-land
# and reap read only that, and a URL stored as given left #4530 without ci-front (2026-12-02, ar-7472).
pr_list() {
  word_list "$(printf '%s' "$1" | tr ',' ' ' | sed -E 's|https?://[^/ ]+/([^/ ]+/[^/ ]+)/pulls?/([0-9]+)[^ ]*|\1#\2|g')"
}

# store_hook: a write here reaches the other machines at once: store-sync pushes the queue and asks as
# agent-queue exits (it does nothing when they are clean, or when this queue is not the store's). The
# entry point arms it for every verb but the read verbs, and phases_resolve when a show rewrote phases:.
# 8>&-: the sync must not inherit the queue lock (fd 8): it would keep .lock held for as long as it
# waits on its own sync lock (store-sync LOCK_WAIT_S), and every queue writer timed out behind it
# (2026-11-18). AGENT_STORE_HOOK: a write made under the hook's own sync starts none, so a sync that
# writes the queue cannot start itself again; a bats stub of store-sync that called agent-queue did,
# ~600 processes that outlived their run and orphan-gc's SIGTERM (ar-4050).
store_hook() {
  [[ "$AQ_DIR/" != "$(store_root)/"* ]] || [ -n "${AGENT_STORE_HOOK:-}" ] ||
    trap 'AGENT_STORE_HOOK=1 store-sync --now --bg 8>&- 2>/dev/null' EXIT
}

# fresh_item <slug>: bring this clone's copy of item <slug> up to origin (store-sync fresh) before a caller
# decides on it. Run outside the queue lock: fresh can run a full sync, whose merges call agent-queue.
# Same guards as store_hook, and a slug that is not a word reads nothing. Fresh bounds its own wait on
# the sync lock, so it is never killed mid-merge. Callers: each transition (the entry point) and a show
# that finds no item (cmd_show).
fresh_item() {
  [[ "$AQ_DIR/" != "$(store_root)/"* ]] || [ -n "${AGENT_STORE_HOOK:-}" ] || [[ "${1:-}" != [A-Za-z0-9]* ]] ||
    AGENT_STORE_HOOK=1 store-sync fresh "$1" 8>&- </dev/null >/dev/null 2>&1 || true
}
