# shellcheck shell=bash
# agent-queue lib/item.sh: The store itself: the queue lock and its miss report (lock-miss), finding an item by slug across the queue and done/, its state, and the index and JSON views (queue_index, items_json, item_json, snap_json, collect) the listings read.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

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
  take_lock -s
  AQ_HELD=shared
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

take_lock() {
  [[ "$LOCK_WAIT" =~ ^[1-9][0-9]*$ ]] || die "AGENT_QUEUE_LOCK_WAIT is whole seconds, not '$LOCK_WAIT'"
  local gate stage=gate
  exec {gate}> "$AQ_DIR/.gate" 8> "$AQ_DIR/.lock" || die "cannot open the queue lock in $AQ_DIR"
  flock -w "$LOCK_WAIT" "$gate" && stage=lock && flock "$@" -w "$LOCK_WAIT" 8 || {
    exec {gate}>&- 8>&-
    lock_miss "$stage" "${1:-}"
    echo "agent-queue: the queue is locked by another writer (who held it: $AQ_LOCK_MISS_LOG)" >&2
    exit "$LOCK_BUSY"
  }
  exec {gate}>&-
}

# lock_miss <gate|lock> [-s]: one JSON line naming this taker, the wait that timed out (stage), its caller, the kernel's locks on .gate and
# .lock (holds or waits, READ or WRITE, and the pid the kernel files each lock under) and every process with either open: the holder, the
# waiters, and any child a holder started, since fd 8 is inherited. Called with both fds closed,
# so the line never lists the taker itself. Best effort: it never changes the exit. Why: 108
# dispatch starts and two runners timed out on the lock with nothing naming the holder (ar-3025).
# The log moves to .1 past 1 MB, so a timeout storm cannot grow it without bound.
lock_miss() {
  local f s line path pids p
  [ ! -f "$AQ_LOCK_MISS_LOG" ] || [ "$(stat -c %s "$AQ_LOCK_MISS_LOG")" -lt 1048576 ] ||
    mv -f "$AQ_LOCK_MISS_LOG" "$AQ_LOCK_MISS_LOG.1"
  {
    for f in .gate .lock; do
      s=$(stat -c %i "$AQ_DIR/$f") || continue
      # /proc/locks names a file <maj:min:inode>, matched on the inode alone: on btrfs it gives the
      # superblock's device (00:24) where stat gives the subvolume's (00:3b), so a full match found
      # no lock at all and every line read "locks":[] (ar-5560, ar-3025: all 195 misses of the 11-25
      # 05:25Z storm named no holder). The pid is the holder's or waiter's.
      awk -v f="$f" -v ino="$s" '{ o = ($2 == "->"); n = split($(6 + o), id, ":") } n == 3 && id[3] == ino {
        printf "lock\t%s %s %s %s\n", f, (o ? "waits" : "holds"), $(4 + o), $(5 + o) }' "$AQ_PROC_LOCKS"
    done
    # One fuser scan for both files: it prints "<path>: <pid>..." per file in use, the path on
    # stderr and the pids on stdout, so the merged stream pairs them. Split at the last colon: the
    # path may hold spaces, a pid never holds a colon.
    fuser "$AQ_DIR/.gate" "$AQ_DIR/.lock" 2>&1 | while IFS= read -r line; do
      path=${line%:*} pids=${line##*:} && f=${path##*/}
      for p in $pids; do
        p=${p%%[!0-9]*}
        [ -n "$p" ] || continue
        printf 'proc\t%s\t%s\t%s\n' "$f" "$p" "$(tr '\0' ' ' < "/proc/$p/cmdline" | cut -c1-300)"
      done
    done
  } 2>/dev/null | jq -Rnc --arg ts "$(date -u -Is)" --arg mode "$([ "${2-}" = -s ] && echo shared || echo exclusive)" \
    --arg stage "$1" --argjson wait "$LOCK_WAIT" --arg cmd "$(tr '\0' ' ' < /proc/$$/cmdline | cut -c1-300)" \
    --arg caller "$(tr '\0' ' ' < /proc/$PPID/cmdline | cut -c1-300)" \
    '[inputs | split("\t")] | {ts: $ts, mode: $mode, stage: $stage, wait: $wait, cmd: $cmd, caller: $caller,
      locks: map(select(.[0] == "lock") | .[1]),
      procs: map(select(.[0] == "proc") | {file: .[1], pid: (.[2] | tonumber), cmd: .[3]})}' \
    >> "$AQ_LOCK_MISS_LOG" 2>/dev/null || true
}

# lock-miss [--hours H] [--max N] -> one line: the lock timeouts lock_miss logged in the last H hours
# (AQ_LOCK_MISS_HOURS, 1) against the bound N (AQ_LOCK_MISS_MAX, 3), with the latest one's command
# and caller, and the pid and command holding .lock when the kernel named one (ar-5560); exit 1 when
# over the bound, 2 when the log cannot be read. The rotated .1 counts too.
# The watch queue-lock-miss runs it: a miss is a line in a file, no event, so the watch samples the rate.
# lock_miss writes ts in UTC (`date -u -Is`) and the log syncs with the store, so lines from every host
# and either side of a DST change compare as strings against a UTC cutoff; lines before 2026-11-21
# carry -08:00 and are all from 2026-11-18. Bound: no hour had a miss but 2026-11-18T11, which had 364.
cmd_lock_miss() {
  local hours="${AQ_LOCK_MISS_HOURS:-1}" max="${AQ_LOCK_MISS_MAX:-3}" cut out n
  while [ $# -gt 0 ]; do
    case "$1" in
      --hours) hours="${2:?--hours needs a number}"; shift 2 ;;
      --max) max="${2:?--max needs a number}"; shift 2 ;;
      *) die "usage: agent-queue lock-miss [--hours H] [--max N]" ;;
    esac
  done
  [[ "$hours" =~ ^[0-9]+$ && "$max" =~ ^[0-9]+$ ]] || die "lock-miss: --hours and --max are whole numbers"
  cut=$(date -u -Is -d "-$hours hours")
  # A missing log (or no .1 yet) is no misses: only a jq failure is unreadable.
  out=$({ cat "$AQ_LOCK_MISS_LOG.1" "$AQ_LOCK_MISS_LOG" 2>/dev/null || :; } | jq -nrR --arg cut "$cut" '
    [inputs | fromjson? | objects | select((.ts // "") >= $cut)] | (last // {}) as $l
    | ([$l.locks[]? | select(startswith(".lock holds")) | split(" ") | {w: .[2], p: (.[3] | tonumber?)}
      | select(.p)] | map(select(.w == "WRITE")) + map(select(.w != "WRITE")) | map(.p)) as $h
    | (first($h[] as $p | $l.procs[]? | select(.pid == $p) | "\(.pid) \(.cmd)") // null) as $who
    | "\(length)\t\($l.ts): \($l.cmd) from \($l.caller)\(if $who then ", held by \($who)" else "" end)"') ||
    { echo "unreadable: $AQ_LOCK_MISS_LOG"; return 2; }
  n="${out%%$'\t'*}"
  printf '%s queue lock misses in the last %sh (bound %s)' "$n" "$hours" "$max"
  [ "$n" -eq 0 ] || printf '; the latest at %s (%s)' "${out#*$'\t'}" "$AQ_LOCK_MISS_LOG"
  echo
  [ "$n" -le "$max" ]
}

items_in() { # state-dir -> item files, oldest first
  local f
  for f in "$1"/*.md; do [ -e "$f" ] && printf '%s\n' "$f"; done | sort
}

# slug_files <slug> <glob-dir>... -> the item files whose `slug:` header is exactly this slug.
# The file name only narrows the search: `*-first.md` also matches `x-first`, and a second
# finish on the same day carries a `-2` suffix.
slug_files() {
  local slug="$1" d f
  shift
  for d in "$@"; do
    for f in "$d"/*"$slug"*.md; do
      [ -e "$f" ] && [ "$(fm_get "$f" slug)" = "$slug" ] && printf '%s
' "$f"
    done
  done
}

item_twins() {
  local slug="$1"
  shift
  echo "agent-queue: $slug is one item in $# active files: $*; nothing was written. Keep the copy that is right and delete the other, then run the command again" >&2
  [ "$BASHPID" = "$$" ] || kill -s "$AQ_TWIN_SIG" "$$"
  exit 1
}

# latest_done <slug> -> the most recently finished item with this slug; the file's mtime breaks a
# tie inside one second, since `finished` is whole seconds for jq's date parser.
latest_done() { slug_files "$1" "$AQ_DIR"/done/* | newest_done; }

# newest_done -> of the done item files on stdin, one a line, the one finished last (row_last_done too).
newest_done() {
  local f
  while IFS= read -r f; do
    printf '%s\t%s\t%s\n' "$(fm_get "$f" finished)" "$(stat -c %.9Y "$f")" "$f"
  done | sort | tail -1 | cut -f3-
}

# find_item <slug> [any] -> the active item with that slug; `any` falls back to the latest
# finished one, so `show` and `set` reach a done item. A slug with more than one active file is one
# item written twice (item_write_ok's why): item_twins stops the command. A lookup with no lock can see
# one file twice, in queued/ and then in running/ as a move renames it, so it looks again under the
# shared lock before it calls that a twin.
find_item() {
  local s f copies=()
  for s in $ACTIVE; do
    while IFS= read -r f; do copies+=("$f"); done < <(slug_files "$1" "$AQ_DIR/$s")
  done
  if [ "${#copies[@]}" -gt 1 ] && [ -z "${AQ_HELD-}" ]; then
    lock_read; find_item "$@"; s=$?; unlock; return "$s"
  fi
  [ "${#copies[@]}" -le 1 ] || item_twins "$1" "${copies[@]}"
  [ "${#copies[@]}" -eq 0 ] || { printf '%s\n' "${copies[0]}"; return 0; }
  [ "${2:-}" = any ] || return 1
  f="$(latest_done "$1")"
  [ -n "$f" ] && printf '%s\n' "$f"
}

state_of() { # file -> its state, from its directory
  local d
  case "$1" in "$AQ_DIR"/done/*) echo "done" ;; *) d="${1%/*}"; echo "${d##*/}" ;; esac
}

# The status of the most recent finished item with this slug, empty if none.
done_status() {
  local f
  f="$(latest_done "$1")"
  [ -n "$f" ] && fm_get "$f" status
}

# header_rows < "<mtime>\t<file>" lines -> one line per file, fields split by \x1f: the file, its
# mtime, then the first slug, finished, status, after, tags, project, mode, phases, weight and
# priority of its header (HDR_AWK).
header_rows() {
  LC_ALL=C awk -F '\t' "$HDR_AWK"'{
    f = $2; delete h
    while ((getline line < f) > 0 && line != "---") if (hdr(line) && !(HK in h)) h[HK] = HV
    close(f)
    printf "%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\n", f, $1, h["slug"], h["finished"],
      h["status"], h["after"], h["tags"], h["project"], h["mode"], h["phases"], h["weight"], h["priority"] }'
}

# queue_index active | done <slug>... -> header_rows for every item file in the active states, or in
# done/ for the files of these slugs. A done file is named <yyyymmdd-hhmmss>-<slug>.md, or
# <slug>-<n>.md when the slug finished twice that day (move_to), so one find lists done/ and one awk keeps
# the names of the wanted slugs, read from the name: a -name pattern per slug matched every name against
# every slug, and the index then read all 12k headers (ar-7521). The header's slug still decides
# (index_rows keys by it). done with no slug reads nothing.
queue_index() {
  local d=() s
  if [ "$1" = done ]; then
    shift
    [ $# -gt 0 ] && [ -d "$AQ_DIR/done" ] || return 0
    find "$AQ_DIR/done" -mindepth 2 -maxdepth 2 -name '*.md' ! -name '.*' ! -path "$AQ_DIR/done/.*" -printf '%T@\t%p\n' |
      LC_ALL=C awk -F '\t' 'NR == FNR { k[$0] = 1; next }
        { n = split($2, P, "/"); b = P[n]; sub(/\.md$/, "", b); sub(/^[0-9]+-[0-9]+-/, "", b); s = b; sub(/-[0-9]+$/, "", s)
          if ((b in k) || (s in k)) print }' <(printf '%s\n' "$@") -
  else
    for s in $ACTIVE; do [ -d "$AQ_DIR/$s" ] && d+=("$AQ_DIR/$s"); done
    [ "${#d[@]}" -eq 0 ] || find "${d[@]}" -maxdepth 1 -name '*.md' ! -name '.*' -printf '%T@\t%p\n'
  fi | header_rows
}

# index_load -> fills the caller's index (items_json declares it) from queue_index: QI_LIVE, the
# slugs with a live item, and by file QI_AFTER, QI_TAGS and, for an item with no weight line, QI_WMETA
# (project, mode and phases). It reads the active states only, so it runs under the shared lock. What
# of done/ the listing needs it records, for done_side to read once the lock is let go: QI_DONE_WANT,
# the slugs the listed active items wait on. done/ holds most of the queue (12k files), so reading it
# under the lock held every writer off for seconds while hub, agent-web and dispatch listed it (ar-5532).
index_load() { # <listed file>...
  local f s
  local -A want=()
  index_rows "$(queue_index active)"
  for f in "$@"; do
    case "$f" in "$AQ_DIR"/done/*) continue ;; esac
    for s in ${QI_AFTER[$f]-}; do want[$s]=1; done
  done
  QI_DONE_WANT=("${!want[@]}")
}

# done_side <header_rows lines of the listed done files (item_recs AQ_RECS_TO)> -> the side table entries (item_side) of those files,
# and QI_ST and QI_FIN for QI_DONE_WANT: each waited-on slug's latest done status and finish, the item
# latest_done picks (finished, then mtime, then path), over the slugs index_load recorded and those the
# listed done files wait on. The listed files' headers come from their records, so done/ is read once;
# a listed file's own line carries mtime 0, its line from the slug read the real one. Only those slugs:
# the index read every done header when a listing held one done item, about 2.5 s at load 13 (ar-7521).
# One awk does what a shell loop per done file did, 0.9 s over a week's 3.6k items (ar-7868): a done
# item's side entry is its `after:` items' latest finish alone (a hold is a queued item's), and only one
# with no weight line goes through item_side, for weight_of. A done file that moves on meanwhile (reopen)
# is read as an older one or as none, as a listing's own read of it is.
done_side() {
  local listed="$1" out f a p mo ph afin
  # shellcheck disable=SC2046 # slugs hold no space
  out="$({ printf '%s\n' "${QI_DONE_WANT[@]}" "$listed"; printf '\035\n'
    queue_index done "${QI_DONE_WANT[@]}" $(cut -d $'\x1f' -f 6 <<<"$listed"); } |
    LC_ALL=C awk -F '\037' -v nw="${#QI_DONE_WANT[@]}" '
      NR <= nw { want[$0] = 1; next }
      $0 == "\035" { q = 1; next }
      $1 == "" { next }
      !q { n++; lf[n] = $1; la[n] = $6; lw[n] = $11; lm[n] = $8 "\037" $9 "\037" $10 }
      $3 != "" { key = $4 "\t" $2 "\t" $1; if (!(key < latest[$3])) { latest[$3] = key; st[$3] = $5; fin[$3] = $4 } }
      END {
        for (s in want) if (s in latest) printf "S\037%s\037%s\037%s\n", s, st[s], fin[s]
        for (i = 1; i <= n; i++) {
          if (la[i] == "" && lw[i] != "") continue
          afin = ""; k = split(la[i], a, " ")
          for (j = 1; j <= k; j++) if (!(fin[a[j]] < afin)) afin = fin[a[j]]
          if (lw[i] == "") printf "W\037%s\037%s\037%s\n", lf[i], lm[i], afin
          else if (afin != "") printf "E\037%s\037%s\n", lf[i], afin
        }
      }')"
  while IFS=$'\x1f' read -r f a p mo ph afin; do
    case "$f" in
      S) QI_ST[$a]="$p"; QI_FIN[$a]="$mo" ;;
      W) item_side "$a" "" "" "" "$p" "$mo" "$ph" "$afin" ;;
      E) printf '%s\x1f\x1f\x1f%s\x1f\x1e' "$a" "$p" ;;
    esac
  done <<<"$out"
}

index_rows() { # <queue_index output>
  local f m slug fin st after tags project mode phases w key
  local -A latest=()
  while IFS=$'\x1f' read -r f m slug fin st after tags project mode phases w _; do
    [ -n "$f" ] || continue
    if [ -n "$slug" ]; then
      case "$f" in
        "$AQ_DIR"/done/*)
          key="$fin"$'\t'"$m"$'\t'"$f"
          [[ "$key" < "${latest[$slug]-}" ]] || { latest[$slug]="$key"; QI_ST[$slug]="$st"; QI_FIN[$slug]="$fin"; } ;;
        *) QI_LIVE[$slug]=1 ;;
      esac
    fi
    [ -z "$after" ] || QI_AFTER[$f]="$after"
    [ -z "$tags" ] || QI_TAGS[$f]="$tags"
    [ -n "$w" ] || QI_WMETA[$f]="$project"$'\x1f'"$mode"$'\x1f'"$phases"
  done <<<"$1"
}

# item_recs <file>... -> one record per item file for ITEM_JQ, all read by one awk: state, file,
# task and the first weight in its header, then its header keys and values; fields end in \x1f and
# the record in \x1e. Header keys by HDR_AWK; the object keeps the last of a repeated key and the
# rules (after, tags, weight) read the first. A file gone by the time it is read (moved or finished
# after the listing) is no item: read as one, it kept its listed state and lost every header, and
# stats crashed on its missing queued: (ar-1405). AQ_HEADS set: the header alone, task empty (items_json --heads).
# AQ_KEYS=<key...>: only those header keys go in the record (the weight field still reads the first weight).
# AQ_RECS_TO=<file>: the records are appended to that file, and each file's header_rows line (mtime 0) goes to
# stdout instead, so a listing reads a done header once (done_side) and never holds a week's 8 MB of records in
# a shell variable: each copy of it cost the shell about 0.07 s (ar-7868).
# It runs in the C locale, as header_rows and queue_index do: they split on ASCII bytes, which no UTF-8
# character holds, so the answer is the same at half the CPU of a UTF-8 locale (ar-7868).
item_recs() {
  printf '%s\n' "$@" | LC_ALL=C AQ_HEADS="${AQ_HEADS-}" AQ_KEYS="${AQ_KEYS-}" AQ_RECS_TO="${AQ_RECS_TO-}" AQ_DONE="$AQ_DIR/done/" AQ_HEADERLESS_LOG="$AQ_HEADERLESS_LOG" AQ_NOW="$(now_utc)" awk "$HDR_AWK$SKIP_AWK"'
  BEGIN { to = ENVIRON["AQ_RECS_TO"]; nk = split(ENVIRON["AQ_KEYS"], ks, " "); for (i = 1; i <= nk; i++) keep[ks[i]] = 1 }
  {
    f = $0; task = ""; body = 0; w = ""; sw = 0; kv = ""; hs = 0; got = 0
    if (to != "") delete h
    while ((r = (getline line < f)) > 0) {
      got = 1
      if (body) { task = task line "\n"; continue }
      if (line == "---") { if (ENVIRON["AQ_HEADS"] != "") break; body = 1; continue }
      if (hdr(line)) {
        if (!nk || HK in keep) kv = kv HK "\037" HV "\037"
        if (HK == "weight" && !sw++) w = HV; if (HK == "slug" && HV != "") hs = 1
        if (to != "" && !(HK in h)) h[HK] = HV
      }
    }
    close(f)
    if (r < 0 && !got) next
    if (index(f, ENVIRON["AQ_DONE"]) == 1) st = "done"; else { st = f; sub(/\/[^\/]*$/, "", st); sub(/.*\//, "", st) }
    if (!hs && st != "done") { skip_headerless(f); next }
    sub(/\n+$/, "", task)
    if (to == "") { printf "%s\037%s\037%s\037%s\037%s\036", st, f, task, w, kv; next }
    printf "%s\037%s\037%s\037%s\037%s\036", st, f, task, w, kv >> to
    printf "%s\0370\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\n", f, h["slug"], h["finished"],
      h["status"], h["after"], h["tags"], h["project"], h["mode"], h["phases"], w, h["priority"] }'
}

# item_side <file> <after> <tags> <weight> <project> <mode> <phases> <after's finish> -> the file's
# entry in ITEM_JQ's side table, from its header values: the hold of a queued item, a weight for an
# item with no weight line, and the finish of its `after:` item; nothing when all three are empty.
item_side() {
  local d HOLD="" WEIGHT="" HOLD_STACK=""
  case "$1" in
    "$AQ_DIR"/done/*) ;;
    *) d="${1%/*}"; [ "${d##*/}" != queued ] || hold_for "$2" "$3" "$1" ;;
  esac
  [ -n "$4" ] || weight_of "$5" "$6" "$7"
  [ -z "$HOLD$WEIGHT$8$HOLD_STACK" ] || printf '%s\x1f%s\x1f%s\x1f%s\x1f%s\x1e' "$1" "$HOLD" "$WEIGHT" "$8" "$HOLD_STACK"
}

# items_json [--rows | --heads] <jq filter> <file>... -> these items as one JSON array (ITEM_JQ) through the filter.
# --rows derives no hold or weight (no index_load, no item_side), so its ready is not a wait: an item
# carries its header keys, state, file and task alone, for a writer that reads only those (collect_rows).
# --heads <keys> reads the header alone and keeps only those keys (item_recs AQ_KEYS): an item is its keys,
# state and file, and no ITEM_JQ field is derived, for a count over header keys alone (class_started). ITEM_JQ
# over a week of done headers cost 0.28 s a listing for fields the count never reads (ar-7521, ar-7868).
# A listing reads every active header once (index_load) and the listed files once (item_recs), and asks each
# hold once (memo), never a fork per file or per `after:` slug. The shared lock covers the active states
# alone: the done index and the listed done files are read after it is let go (ar-5532).
items_json() {
  local rows="" heads="" keys="" build="$ITEM_JQ" filter f a w p mo ph s afin
  case "$1" in
    --rows) rows=1; shift ;;
    --heads) rows=1 heads=1 keys="${2:?}" build="$HEADS_JQ"; shift 2 ;;
  esac
  filter="$1"
  shift
  [ $# -gt 0 ] || { unlock_read; jq -nc "[] | $filter"; return; }
  local -A LIST_MEMO=() QI_LIVE=() QI_ST=() QI_FIN=() QI_AFTER=() QI_TAGS=() QI_WMETA=()
  local LIST_MEMO_ON=1 recs listed="" act=() old=() rc
  local -a QI_DONE_WANT=()
  for f in "$@"; do
    case "$f" in "$AQ_DIR"/done/*) old+=("$f") ;; *) act+=("$f") ;; esac
  done
  recs="$(mktemp)" || { unlock_read; return 1; }
  [ -n "$rows" ] || index_load "$@"
  [ ${#act[@]} -eq 0 ] || AQ_HEADS=$heads AQ_KEYS=$keys AQ_RECS_TO="$recs" item_recs "${act[@]}" >/dev/null
  unlock_read
  # A listing with no side table (--rows, --heads) reads no done index, so its done records go straight to jq.
  [ ${#old[@]} -eq 0 ] || [ -n "$rows" ] || listed="$(AQ_HEADS=$heads AQ_KEYS=$keys AQ_RECS_TO="$recs" item_recs "${old[@]}")"
  {
    # done_side first: it sets QI_ST and QI_FIN, which the active items' holds and finishes read.
    [ -n "$rows" ] || {
      done_side "$listed"
      for f in "${act[@]}"; do
        a="${QI_AFTER[$f]-}" w=1 p="" mo="" ph="" afin=""
        for s in $a; do [[ "${QI_FIN[$s]-}" < "$afin" ]] || afin="${QI_FIN[$s]-}"; done
        [ -z "${QI_WMETA[$f]+x}" ] || { w=""; IFS=$'\x1f' read -r p mo ph <<<"${QI_WMETA[$f]}"; }
        item_side "$f" "$a" "${QI_TAGS[$f]-}" "$w" "$p" "$mo" "$ph" "$afin"
      done
    }
    printf '\x1d'
    cat -- "$recs"
    [ ${#old[@]} -eq 0 ] || [ -z "$rows" ] || AQ_HEADS=$heads AQ_KEYS=$keys item_recs "${old[@]}"
  } | jq -Rsc "$build | $filter"
  rc=$?
  rm -f -- "$recs"
  return "$rc"
}

# item_json <file> [<var>] -> that item as one JSON object, on stdout or, given a var, into it. One item
# asks the store for its own `after:` items instead of reading the whole queue's index, once the lock is let
# go, as a listing reads done/. A caller under the shared lock that wants the object in a variable passes
# the var: in a $(...) the unlock is the subshell's, and the caller held the lock through every hold the
# item derives and whatever it did with the answer (show --points held it through notes board, ar-5532).
item_json() {
  local f m slug fin st a tags project mode phases w d s fs afin="" recs out
  IFS=$'\x1f' read -r f m slug fin st a tags project mode phases w _ < <(printf '0\t%s\n' "$1" | header_rows)
  recs="$(item_recs "$1")"
  unlock_read
  [ -n "$recs" ] || return 1 # no slug header: item_recs named it on stderr, and an empty answer is not an item
  for s in $a; do
    d="$(latest_done "$s")"; [ -n "$d" ] || continue
    fs="$(fm_get "$d" finished)"; [[ "$fs" < "$afin" ]] || afin="$fs"
  done
  out="$({ item_side "$1" "$a" "$tags" "$w" "$project" "$mode" "$phases" "$afin"; printf '\x1d%s' "$recs"; } |
    jq -Rsc "$ITEM_JQ | .[]")" || return
  if [ -n "${2-}" ]; then printf -v "$2" '%s' "$out"; else printf '%s\n' "$out"; fi
}

# class_cfg [--mix] -> AQ_CLASSES on one line: a class list, a window_days of whole days (default 7)
# a lag_places, when set, of a number not below 0, and a min_live per class, when set, of a whole number not below 0. Plain, it is the order's config and needs
# `on: true`; --mix (agent-queue mix) takes it on or off and also needs a starve_days of whole days
# (default 3) inside the window. Only mix checks starve_days, so
# a bad watch setting never turns the order off. Any other file fails, printing nothing (a file that is not
# JSON: jq's error). `on` is the setting classes.on: the file's value, or a live `settings set classes.on` laid
# over it (settings_json_overlay), whose malformed row fails it too, named on stderr.
class_cfg() {
  local doc
  [ -r "$AQ_CLASSES" ] && doc=$(settings_json_overlay classes "$AQ_CLASSES") || return 1
  jq -ce --argjson mix "$([ "${1:-}" = --mix ] && echo true || echo false)" 'def days: type == "number" and . >= 1 and . == floor;
    select(($mix or .on == true) and (.classes | type) == "array" and (.classes | length) > 0 and (.window_days // 7 | days)
      and (.lag_places == null or (.lag_places | type == "number" and . >= 0))
      and all(.classes[]; .min_live == null or (.min_live | type == "number" and . >= 0 and . == floor))
      and (($mix | not) or ((.starve_days // 3 | days) and (.starve_days // 3) <= (.window_days // 7))))' \
    <<<"$doc" 2>/dev/null
}

# class_started <cfg> -> started_counts (STARTED_JQ) over each class's started items that closed in the last
# window_days or are still running, waiting or in review (the mix's count, so a class that just started one
# is not picked again as if it had not). It reads without the lock: an item moves between states by a rename
# and a write rewrites it by one, so a race miscounts one item at worst, and a second lock wait per listing
# would double every list's wait under load (a held lock made each 10 s on 2026-11-18).
class_started() {
  local cfg=$1 FILES=()
  list_files done --since "$(window_day "$cfg")" running waiting review
  items_json --heads "$CLASS_KEYS $STARTED_KEYS" "$CLASS_JQ $STARTED_JQ $cfg"' as $cfg | started_counts($cfg)' "${FILES[@]}"
}

# window_day <cfg> -> the first day of the mix window: window_days back, today counting as one.
window_day() { since_day "$(($(jq -r '.window_days // 7' <<<"$1") - 1))"; }

# mix_json [<states...> [--date D] [--since D]] -> a jq expression for the class config plus `done` and
# `live`, class_started's window and live counts (MIX_JQ's base); null when AQ_CLASSES is not `on` or
# class_cfg refuses it. Given the listing's own states and days, a listing that holds the whole window
# (running, waiting, review and done since its first day) counts its own rows, read once: the expression
# then reads the listed array, kept to the window. Reading done/ a second time cost a hub listing
# 0.7 s of its 5 (ar-7706).
mix_json() {
  local cfg w since="" st=" "
  cfg="$(class_cfg)" || { echo null; return 0; }
  while [ $# -gt 0 ]; do
    case "$1" in --since) since="$2"; shift 2 ;; --date) shift 2 ;; *) st+="$1 "; shift ;; esac
  done
  if [ -n "$since" ] && [[ "$st" == *" running "* && "$st" == *" waiting "* && "$st" == *" review "* && "$st" == *" done "* ]] &&
    w="$(window_day "$cfg")" && [[ ! "$since" > "$w" ]]; then
    printf '(%s as $cfg | [.[] | select(.state == "running" or .state == "waiting" or .state == "review"
      or (.state == "done" and (.file | split("/") | .[-2]) >= "%s"))] | started_counts($cfg) | $cfg + {done: .window, live: .live})' "$cfg" "$w"
    return 0
  fi
  class_started "$cfg" 2>/dev/null | jq -c --argjson cfg "$cfg" '$cfg + {done: .window, live: .live}' 2>/dev/null || echo null
}

# order_filter <states...> -> ORDER with $rowprio (row_prios), $agestep and $agenow bound. A listing with
# queued items binds $mix (mix_json, given the listing's states and days); any other orders without it, so a
# read of running or done items pays no read of done/. $agenow is AQ_AGE_NOW, else the wall clock.
order_filter() {
  local mix=null rows agenow="$AQ_AGE_NOW"
  [[ " $* " != *" queued "* ]] || mix="$(mix_json "$@")"
  rows="$(row_prios "$@")"
  [ -n "$agenow" ] || printf -v agenow '%(%s)T' -1
  printf '%s %s %s %s %s %s as $mix | %s as $rowprio | %s as $agestep | %s as $agenow | %s' \
    "$HUMAN_ASK_JQ" "$CHAIN_JQ" "$CLASS_JQ" "$STARTED_JQ" "$MIX_JQ" "${mix:-null}" "${rows:-null}" "$AQ_AGE_STEP" "$agenow" "$ORDER"
}

# list_files <states...> [--date D] [--since D] -> appends the caller's FILES with the item files in
# those states, each state oldest first; done is one day (--date, today by default) or every day
# from --since on, which wins.
list_files() {
  local states=() date="" since="" s d n f
  while [ $# -gt 0 ]; do
    case "$1" in --date) date="$2"; shift 2 ;; --since) since="$2"; shift 2 ;; *) states+=("$1"); shift ;; esac
  done
  for s in "${states[@]}"; do
    if [ "$s" = "done" ] && [ -n "$since" ]; then
      for d in "$AQ_DIR"/done/*/; do
        n="${d%/}"; n="${n##*/}"
        [ -d "$d" ] && [[ ! "$n" < "$since" ]] || continue
        for f in "$d"*.md; do [ -e "$f" ] && FILES+=("$f"); done
      done
    elif [ "$s" = "done" ]; then
      for f in "$AQ_DIR/done/${date:-$(date +%F)}"/*.md; do [ -e "$f" ] && FILES+=("$f"); done
    else
      while IFS= read -r f; do FILES+=("$f"); done < <(items_in "$AQ_DIR/$s")
    fi
  done
}

# snap_json <jq filter> <states...> [--date D] [--since D] -> items_json of those states. With no
# lock held it takes the shared one for the listing and the read alone (items_json lets it go), so it
# runs where it reads: a $(...) cannot let go of a lock its parent holds.
snap_json() {
  local rows="" filter FILES=()
  [ "$1" != --rows ] || { rows=--rows; shift; }
  filter="$1"
  shift
  [ -n "${AQ_HELD-}" ] || lock_read
  list_files "$@"
  items_json $rows "$filter" "${FILES[@]}"
}

# collect <states...> [--date D] [--since D] -> a JSON array of items, in queue order.
collect() { snap_json "$(order_filter "$@")" "$@"; }

# collect_rows <states...> -> collect for a writer that reads only an item's slug, row and plan
# under the exclusive lock (link_row, repoint_row, add_plan): no hold, weight, ready or order is
# derived, which asked gh, rbw and asks for every queued item, about 2.5 s on 611 items (ar-2544).
collect_rows() { snap_json --rows . "$@"; }

# board_ids <board>:<key>... -> `notes board --json --id` of those rows' keys, each asked once: every row
# with one of those ids wherever it sits (open in any version, closed, dropped, rolled into a version
# note), so a listing reads only the rows its items work. The whole feed with 60 days of closed rows was
# 18.6 MB and 2.1 s per list at load 13, read twice with the row priorities (ar-7521). Nothing, and no
# read, when no key is given.
board_ids() {
  local k ids=()
  local -A seen=()
  for k in "$@"; do
    k="${k##*:}"
    [ -n "$k" ] && [ -z "${seen[$k]+x}" ] || continue
    seen[$k]=1 ids+=(--id "$k")
  done
  [ "${#ids[@]}" -eq 0 ] || notes board --json "${ids[@]}"
}

# sizing_join <items json array> -> the array with each item's `points` and `size` band read from the
# board row it works (item_row's "<board>:<key>"), the one size store: board_ids names both on every
# row, open or closed; an open copy of a row wins over a closed one. An item with no row, or whose row
# is gone, keeps the `size:` it was started with and has no points. A board that cannot be read joins
# nothing: the list is still the queue.
sizing_join() {
  local joined keys=()
  mapfile -t keys < <(jq -r '.[].row // empty' <<<"$1" 2>/dev/null)
  [ "${#keys[@]}" -gt 0 ] && command -v notes >/dev/null && joined="$(jq -c --slurpfile b <(board_ids "${keys[@]}" 2>/dev/null |
    jq -c '[.rows[]? | select(.project != null and .id != null) | {key: (.project + ":" + .id), value: {points, size}, open: (.state == "open" or .state == "doing")}]
      | sort_by(.open) | map(del(.open)) | from_entries' 2>/dev/null) '
    ($b[0] // {}) as $m
    | map(($m[.row // ""] // {}) as $r
      | (if $r.size then .size = $r.size else . end) + (if $r.points then {points: $r.points} else {} end))' <<<"$1" 2>/dev/null)" &&
    [ -n "$joined" ] && { printf '%s\n' "$joined"; return 0; }
  printf '%s\n' "$1"
}
