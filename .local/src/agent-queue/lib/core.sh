# shellcheck shell=bash
# agent-queue lib/core.sh: Small helpers every verb shares: die, the calls into the Rust store core (aq_store: lock, find_item, latest_done, state_of, move_to), the caller's session, account and host identity (hand_start, hand_host), the item frontmatter and row readers (fm_body, item_row, item_event, mark_row), slugs, priority ranks and project resolution.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

die() { echo "agent-queue: $*" >&2; exit 1; }

# lazy_lib <file>... -> a stub for each function a file defines at column 0, which sources that file on its first
# call and then runs the real function, so a run loads the libs it calls, not all of them (sourcing every lib
# was about 40 ms of each start; ar-9957). A load inside a $(...) is lost with its subshell, so the next call
# loads the file again. What a lazy lib must keep: tests/unit/agent_queue/lazy_libs.bats.
lazy_lib() {
  local stubs
  stubs=$(awk -v q="'" '/^[A-Za-z_][A-Za-z0-9_]*\(\)/ { n = $0; sub(/\(\).*/, "", n)
    printf "%s() { lazy_lib_load %s || return; %s \"$@\"; }\n", n, q FILENAME q, n }' "$@") || die "lazy_lib: cannot read $*"
  eval "$stubs"
}
# lazy_lib_load <file>: sources it once a shell. A second call means the file left a stub of its own standing
# (a guard returned before the definitions), which would call itself forever: it fails instead.
lazy_lib_load() {
  case ":${_LAZY_LOADED-}:" in *":$1:"*) die "lazy_lib: $1 is loaded and still did not define ${FUNCNAME[1]}" ;; esac
  _LAZY_LOADED="${_LAZY_LOADED-}:$1"
  # shellcheck source=/dev/null
  . "$1"
}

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

# An op that calls `notes` (the story row, the taken rows) runs with fd 8, the queue lock, closed, as the notes
# function below does, so a board write's detached lab-refresh never inherits it.
aq_story() { aq_store "$@" 8>&-; }

# Mutations take one lock, so the web page, the shepherd and the dispatcher never interleave.
# The wait is a timeout guard, not a delay: a writer holds it for milliseconds.
# AQ_HELD names the lock this process holds (excl or shared), so a read under it takes no second one.
lock() {
  mkdir -p "$AQ_DIR" || die "cannot create $AQ_DIR"
  take_lock
  AQ_HELD=excl
}

# Reads share the lock, so a list never sees an item a writer is moving between active states. done/ is read after
# the lock is let go (src/queue/items.rs): an item reopened in that gap is in neither list, and its `after:`
# dependents read its older done status; dispatch re-checks a start under the exclusive lock. AQ_LOCK_PID is the
# shell that took it, so only that shell hands it to an op to let go (items_own, below).
lock_read() {
  [ -d "$AQ_DIR" ] || return 0
  take_lock --shared
  AQ_HELD=shared AQ_LOCK_PID=$BASHPID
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

# unlock -- let the lock go. A shared one is let go once the item files are read (the items ops, src/queue/items.rs,
# and item_json and collect_rows after them): what a listing derives from them (holds, order, sizes) asks gh, rbw, asks and notes for
# seconds, and a writer gives up after LOCK_WAIT (ar-2427).
unlock() {
  exec 8>&-
  AQ_HELD=""
}

unlock_read() { [ "${AQ_HELD-}" != shared ] || unlock; }

# items_call <own> <op> <arg>... -- an items op of the store core (src/queue/items.rs) with the hold world (hold_call).
# <own> is 1 when the calling shell holds the shared lock itself (items_own, read before any pipe or $(...) forks):
# the op then gets fd 8 and lets the lock go once the active files are read (--unlock-fd), before done/ and the
# hold probes, since the lock covers the active states alone and a writer gives up after LOCK_WAIT (ar-5532). Any
# other caller's fd 8 is closed, as hold_run closes it. Exit 1 is the op's no (item-one: no item); any other
# failure stops the command (store_rc).
items_call() {
  local own="$1"; shift
  if [ -n "$own" ]; then hold_call "$@" --unlock-fd 8 || store_rc $?; else hold_call "$@" 8>&- || store_rc $?; fi
}

# items_own -> sets the caller's own to 1 when this shell, not a subshell of it, holds the shared lock (lock_read
# sets AQ_LOCK_PID), else empty. Let go from a subshell's copy of fd 8, the lock would be gone under a caller that
# still reads by it. A variable, not stdout: a $(...) is a subshell, whose BASHPID is never the lock's.
items_own() { own=""; [ "${AQ_HELD-}" != shared ] || [ "${AQ_LOCK_PID-}" != "$BASHPID" ] || own=1; }

# item_json <file> [<var>] -> that item as one JSON object (the store's item-one), on stdout or, given a var, into
# it; exit 1 when the file is no item. A caller under the shared lock that wants the object in a variable passes
# the var: in a $(...) the op is the subshell's, which cannot let this shell's lock go, and the caller held
# the lock through every hold the item derives (show --points held it through notes board, ar-5532).
item_json() {
  local out own
  items_own
  out="$(items_call "$own" item-one "$1")" || { unlock_read; return 1; }
  unlock_read
  if [ -n "${2-}" ]; then printf -v "$2" '%s' "$out"; else printf '%s\n' "$out"; fi
}

# collect_rows <states...> -> a JSON array of those states' items for a writer that reads only an item's slug, row
# and plan under the exclusive lock (link_row, add_plan): the store's item-list --bare, which derives no hold,
# weight, ready or order (those asked gh, rbw and asks for every queued item, about 2.5 s on 611 items, ar-2544).
# With no lock held it takes the shared one for the read, which the op lets go.
collect_rows() {
  local own rc
  [ -n "${AQ_HELD-}" ] || lock_read
  items_own
  items_call "$own" item-list --bare --states "$*" </dev/null
  rc=$?
  unlock_read
  return "$rc"
}

# item_write_ok <file> -- an item write is made with the queue lock held exclusively by this process;
# anything else dies, naming the calls that got here. The path is the caller's to find under that lock,
# and a rewrite of a file gone meanwhile writes nothing (fm_set, header_del). Why: on
# 2026-11-29 a rewrite of P0's queued file that ran while a start moved it renamed its copy back as
# queued/, beside the running one, and every set and claim after went to that copy (plan
# cheerful-stardust P12). fm_set (FM_GUARD), header_del, move_to and retask's rewrite call it; add writes a new file under the lock it takes.
item_write_ok() {
  [ "${AQ_HELD-}" = excl ] || die "$1 was to be written without the queue lock (${FUNCNAME[*]:1}): nothing was written"
}

# find_item <slug> [any [<sid>]] -> the active item with that slug; `any` falls back to the latest finished
# one, so `show` and `set` reach a done item; <sid> prefers the latest finished one naming that session when
# the active copy does not. A slug with more than one active file is one item written twice: store_rc stops the command. With no lock held, the op looks again under the shared lock before
# it calls two copies twins, since a move renames a file from one state to another (store.rs).
find_item() { aq_store find "$1" ${2:+"$2"} ${3:+--sid "$3"} ${AQ_HELD:+--held} || store_rc $?; }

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
# slug finished twice in a day) gets a numeric suffix; the items engine (src/queue/items.rs done_fins) reads the slug back from it.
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

# names_sid <file> <id>: the item's sessions: lists Claude session <id> (claim, show --sid).
names_sid() { case " $(fm_get "$1" sessions) " in *" $2 "*) return 0 ;; esac; return 1; }

# The Claude session id of the caller, which every reader of a session (outcomes, fleet-bench,
# day-log, Langfuse) keys on. Claude Code exports it to every command it runs.
claude_sid() { [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] && printf '%s\n' "$CLAUDE_CODE_SESSION_ID"; }

# The caller's Claude account as fleet-dispatch start records it: its name in the accounts file
# (`store account-name`, agent-core's account.rs). fleet-bench sources puts a landed item on a source by its `account:`, and a hand
# session's outcome row, the other way to one, lands only when the session ends.
claude_account() { aq_store account-name "${CLAUDE_CONFIG_DIR:-}" || store_rc $?; }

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

# hand_host -> this machine's fleet name when it is a fleet worker (in the roster), whoever holds the lease;
# else nothing. The item's run is on this machine, in a tmux session hand_start records or only as the Claude
# ids it claims (a hub window, the main checkout), and a holder's fleet-dispatch reap reads an item with no
# `host:` as its own: a live session on a worker read as gone and its item failed (ar-5957, ar-2000-prom-zsh
# 2026-11-23), and one with no tmux session was read by the holder's own agent-panel and processes, so
# razer-laptop settled four live workstation sessions on 2026-12-07 and started a second session on one
# (ar-4935 P3). The holder records itself too: the lease moves, and an item its holder started with no `host:`
# read as the next holder's own, so on 2026-12-08 the workstation, holder from 15:45, failed razer-laptop's
# live plesa-wlak-me-through-expressive-p16 at 15:51 and 32 reaps in 7 days found no transcript to name an
# end by (uncaused_close_share). A reader on the machine `host:` names reads it as its own (item_sessions).
# The roster test keeps a host the reap cannot reach (one not in the roster) off the item, since reap reads an
# unlisted host as a gone session.
hand_host() {
  local me
  me="$(this_host)"
  # shellcheck source=../lib/fleet-hosts.sh
  declare -F fleet_host >/dev/null || . "${FLEET_HOSTS_LIB:-$AQ_BIN/../lib/fleet-hosts.sh}"
  fleet_host "$me" >/dev/null 2>&1 || return 0
  printf '%s\n' "$me"
}

# --- the file format ---
# `key: value` lines, a `---` line, then the task as typed, and last any `## Comments` block (COMMENTS_AWK).
# fm_get and fm_set are frontmatter.sh's. fm_body reads the file by redirect for the same reason (ar-3455).
# fm_body <file> -> the task, the comment block cut; fm_comments <file> -> the block's comment lines, none without one.
fm_part() {
  awk -v part="$2" "$COMMENTS_AWK"'f { b = b (n++ ? "\n" : "") $0 } $0 == "---" { f = 1 }
    END { c = cm_split(b); if (part == "comments") { if (c) print CM } else if (c) print CM_TASK; else if (n) print b }' 2>/dev/null <"$1"
}
fm_body() { fm_part "$1" task; }
fm_comments() { fm_part "$1" comments; }

# item_row <file> -> the "<board>:<key>" of the row the item works, as the items engine reads `row` (src/queue/items.rs derive_row): its
# `row:`, else the board row it was promoted from (`from: board:`), else nothing. Every reader of an
# item file's row goes through it, so a promoted item (`from: board:`, a promote's add by dispatch or
# by the human's `fleet-dispatch start`/`promote`) marks and closes its row like a `row:` one.
item_row() {
  local row
  row="$(fm_get "$1" row)"
  [ -n "$row" ] || case "$(fm_get "$1" from)" in board:*) row="$(fm_get "$1" from)" row="${row#board:}" ;; esac
  printf '%s' "$row"
}

# item_event <action> <file> [--to <state>] [--why <why>] [--by <who>] -> the item's write on the chain log (stage queue),
# naming the item, its project, its row's key, its PR and merge commit, and its writer as AQ_BY when the caller set
# one and the flags name none; an add's queue and a close wake the fleet-dispatch kick (fleet src/queue/itemevent.rs).
# Under the lock, the op holds it on a copy of fd 8 and lets 8 go, so notes is a child of a lock holder that inherits
# no lock (agent_queue_lock.bats, ar-5532). Best effort: a record that fails is a stderr line.
item_event() {
  aq_store item-event --action "$1" --file "$2" --aq-by "${AQ_BY:-}" --wake-lib "$AQ_BIN/../lib/dispatch-wake.sh" \
    ${AQ_HELD:+--fd 8} "${@:3}" || store_rc $?
}

# slugify <text> [max]: the first line of text as a slug, cut to max characters (default 40, the cap on a slug
# derived from a title). add's own slug is cut in its store op (src/queue/takes.rs SLUG_MAX and SLUG_TEXT_MAX).
# Rust: fleet src/queue/takes.rs. The text goes on stdin: a task text can pass the 128 KiB one argument may hold.
slugify() { printf '%s' "$1" | aq_store slugify --max "${2:-40}" || store_rc $?; }

# since_day <value> -> the local day a --since names: YYYY-MM-DD as given, Nd or N that many days
# ago (up to 4 digits: date reads a longer run, like 20261114, as a time of day); anything else
# dies. item-list --states compares days as strings, so an unparsed `7d` sorted after every day and read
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
# and the project must reach a checkout through the registry. A game inside a repo is runnable; a notes-only
# project is not. With no map there is nothing to ask (src/queue/addsteps.rs project_resolve).
project_resolve() { aq_store project-resolve "$1" --map "$AQ_MAP" || store_rc $?; }

# project_of_cwd -> the project the map registers the working directory's main checkout under, else nothing
# (src/queue/additem.rs cwd_project).
project_of_cwd() { aq_store cwd-project --map "$AQ_MAP" || store_rc $?; }

# aq_project_board <project> -> "<board><TAB><profile><TAB><row code>" of the lab sheet the project's rows
# go on: the project its `owner` names (dotfiles: its work counts on agent-runtime), else its `board`
# (dotfiles-private -> agent-runtime), else its own, the order project_board in project-name.sh uses (named apart: the same name would let that file replace this one).
# Profile and code are empty when that board has no sheet. The store op project-board is the one reader (fleet src/queue/story.rs).
aq_project_board() { aq_store project-board --project "$1" --map "$AQ_MAP" || store_rc $?; }

# return_files_row <item file> -> rc 0 when a return of the item files it a new row (return_chain), so its work
# waits on the board and is not lost (ar-10197): it has none, no machine filer (from: auto:*) files it again when
# due, and its project's rows go on a lab sheet (aq_project_board names a profile). Otherwise a return of it with
# no row is the cancel guard's (human-work reads the same test).
return_files_row() {
  local b
  [ -z "$(item_row "$1")" ] && [[ "$(fm_get "$1" from)" != auto:* ]] || return 1
  b="$(aq_project_board "$(fm_get "$1" project)")" || return 1
  b=${b#*$'\t'}
  [ -n "${b%%$'\t'*}" ]
}

# notes runs with 8>&- wherever it is called, since much of it runs under a queue lock (item_event, mark_row,
# the row edits): a board write spawns a detached lab-refresh (notes-cli lab_refresh::kick) that would hold .lock
# through an inherited fd 8 after its holder let go (take_lock, ar-5532). Defined only with notes on PATH, so
# `command -v notes` still answers for the binary.
if type -P notes >/dev/null; then notes() { command notes "$@" 8>&-; }; fi

# The board rows an item stands for are Rust (fleet src/queue/takes.rs, ops in takesops.rs), each of which
# writes through notes, the rows' one writer. The item is the state and the row its view, so a row a write
# cannot reach warns on stderr and the move stands.
# mark_row <file> <run|start> -- the item's board row records its queue state: `run` adds run:MMDD (the sweep
# puts the row in Now), `start` takes it off again (Next up); each row it `takes:` is marked first (mark_takes).
mark_row() { aq_story mark-row --file "$1" --verb "$2" || store_rc $?; }

# unstart_takes <board>:<id>... -- each taken row un-started under its own profile and owner, unless a live item still
# takes or works it (live_owner row); a row no longer open is left. rc 1 when notes failed, naming each row (src/queue/setrows.rs).
unstart_takes() { aq_story unstart-takes --rows "$*" ${AQ_HELD:+--held} || store_rc $?; }

# mark_takes <file> <run|start> -- mark_row's verb on each row the item takes.
mark_takes() { aq_story mark-takes --file "$1" --verb "$2" || store_rc $?; }

# item_takes <file> -> the `<board>:<id>` of each row the item takes besides its own, one a line: the rows
# its landing closes and that no other item may work (live_owner row). Its own `row:` is never listed twice.
item_takes() { aq_store item-takes --file "$1" || store_rc $?; }

# takes_do <verb> <board>:<id>... -- `notes ptask <verb> <id>` on each taken row still open or started, on its
# own sheet and lane (the human sheet for a human row: no --owner agent), found in one `notes board --json` read.
takes_do() {
  local verb=$1
  shift
  [ $# -gt 0 ] || return 0
  aq_story takes-do --verb "$verb" --rows "$*" || store_rc $?
}

# takes_resolve <ids> -> the ids as `<board>:<id>`, one a line, each the one open or started row of that id on a
# board (`<board>:<id>`, or a bare `<code>-<n>` on whichever board holds it), as --row finds one. A word that
# names no such row, or two, dies naming it.
takes_resolve() { aq_story takes-resolve --takes "$1" || store_rc $?; }

# word_list <value> -> a comma or space list as one line of words split by single spaces, each once:
# the form `tags:` and `after:` store.
word_list() {
  printf '%s' "$1" | tr ',' ' ' | awk '{ for (i = 1; i <= NF; i++) if (!seen[$i]++) o = o (o == "" ? "" : " ") $i } END { print o }'
}

# pr_list <value> -> word_list with each forge PR URL (https://<host>/<owner>/<repo>/pull/<n>, or Forgejo's
# /pulls/<n>) written <owner>/<repo>#<n>, the one form `pr:` and `open_pr:` store: agent-land
# and reap read only that (2026-12-02, ar-7472).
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
# the sync lock, so it is never killed mid-merge. Callers: each transition (the entry point), a show --sid whose copy does not name that session, and a show
# that finds no item (src/queue/lists.rs fresh_item runs the same store-sync call).
fresh_item() {
  [[ "$AQ_DIR/" != "$(store_root)/"* ]] || [ -n "${AGENT_STORE_HOOK:-}" ] || [[ "${1:-}" != [A-Za-z0-9]* ]] ||
    AGENT_STORE_HOOK=1 store-sync fresh "$1" 8>&- </dev/null >/dev/null 2>&1 || true
}

# row_reopened <board>:<key> <finished> [<profile>] -> 0 when the notes log shows the row reopened at or
# after <finished> (an item's ISO time): new work since that item. 1 when it shows none, 2 when the log
# cannot be read, the op fails, or <finished> is empty. A `done` event is no proof of a close (ar-6517); a row flipped
# open by hand in nvim writes no event, so it reads 1 (src/queue/addcheck.rs reopened).
row_reopened() { aq_store row-reopened --row "$1" --since "$2" --profile "${3-}" || { local rc=$?; [ "$rc" -le 2 ] || rc=2; return "$rc"; }; }

# live_owner <kind> <value> [<self slug>] -> the active items that own <value>, one `<slug><TAB><state><TAB><session>`
# a line (none when it is free), <self slug> not counted. The one reader of the queue for "who has this
# already", read once under whatever lock the caller holds; each caller decides what an owner means (warn,
# refuse, keep). Kinds, by value:
#   area  <project>:<area>      another item of the project on the same `area:`
#   cause cause:<id>            a `cause:` tag; a later phase of AQ_ITEM_PLAN (add --plan) is the same work
#   row   <board>:<row id>      the row it works (`row:`) or takes (`takes:`)
#   pr    <owner>/<repo>#<N>    a PR in its `pr:` or `open_pr:`; a `validate` item reviews its author's PR and owns none
#   plan  <file>[#<phase>]      an item of the plan (its `plan:` field, or a task naming the file, never a canary's replay:
#                               PLAN_ITEMS_JQ); with a phase, the item
#         holding that phase: `phases:` of its `plan:`, else its task's first line ("P4 of <plan>", "Plan: <plan> phase 4")
#         or a task line opening with add_plan's brief ("Phase 4 of the plan <plan>", a phase promoted from its row)
# The store op `owners` reads it (fleet src/queue/owners.rs), under the shared lock unless this process holds one.
# The op never answers no with exit 1, so any failure (a locked queue, a build older than the op, a lock it cannot
# open) stops the whole command through store_rc, with the op's why on stderr: a check that could not run never
# reads as no owner, or an add would file a second item on owned work.
live_owner() {
  aq_store owners --kind "$1" --value "$2" --self "${3:-}" --own-plan "${AQ_ITEM_PLAN:-}" ${AQ_HELD:+--held} || store_rc $?
}

# owner_check <flag> <value>... -- the owner checks of src/queue/addcheck.rs over the live items, under the lock
# this process holds (AQ_HELD) or a shared one taken for the read: one red, one PR, one plan phase and one board
# row each have one live item. A refusal exits as die did (1), or AQ_EX_OWNED for a row; a warning goes on.
owner_check() {
  local rc=0
  aq_store owner-check ${AQ_HELD:+--held} --me "${AGENT_QUEUE_ITEM:-}" --own-plan "${AQ_ITEM_PLAN:-}" "$@" || rc=$?
  case "$rc" in
    0) return 0 ;;
    1 | "$AQ_EX_OWNED") exit "$rc" ;;
  esac
  store_rc "$rc"
}
