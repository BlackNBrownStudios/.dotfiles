# shellcheck shell=bash
# Sourced by fleet-triage: the ask a spent red gets (ar-6929) and the files that keep it. Uses its say, now,
# key_watch, watch_fault, TRIAGE_ASK_CMD, TRIAGE_SPENT_FILE, TRIAGE_HELD_FILE, TRIAGE_FIX_DAYS,
# TRIAGE_ESCALATE_MODEL, KPI_BOARD and triage_ask_held.

# triage_human_key <keys> -> the first of <keys> (space-separated) that capabilities.md's human-only table
# lists, as `agent-ask capability-keys` reads it; rc 1 when none does or the table cannot be read, so a final
# item that names no human action, or a key that is not one, asks no one.
triage_human_key() {
  [ -n "$1" ] || return 1
  local known k
  known=$($TRIAGE_ASK_CMD capability-keys 2>/dev/null) && [ -n "$known" ] || return 1
  for k in $1; do
    grep -qxF -- "$k" <<<"$known" && { printf '%s' "$k"; return 0; }
  done
  return 1
}

# red_family <key> <cause> -> what one ask stands for across a cause's siblings: a firing alert's name (one
# ConvergenceDrift ask for every host it fires on), a watch's name and the fault its manifest's `fault:`
# reads off its evidence (watch_fault: fleet-liveness:dream, so one runner's spent ask is not another's),
# else the cause itself.
red_family() {
  local w f
  if [[ "$1" == 'check(alert): '* ]]; then w=${1#'check(alert): '}; printf '%s' "${w%% *}"
  elif w=$(key_watch "$1"); then f=$(watch_fault "$w"); printf '%s%s' "$w" "${f:+:$f}"
  else printf '%s' "$2"; fi
}

# triage_watch_now <key> -> the first words of what the red's watch printed on its last run, one line (its
# probe output in TRIAGE_WATCH_STATE), else `(no watch output)`. A spent ask carries it as "What the watch says now:",
# the one thing a `wait` answer may rest on: the owner's note above it says what the red was, and the judge
# answered wait from a note's 11-29 paused schedule while the watch's own output showed a real failure
# (ask Kl5TLG, ar-9015). agent-ask's judge sends a wait with no output here to the human (stale_wait).
triage_watch_now() {
  local w out
  w=$(key_watch "$1") && out=$(head -c 700 "$TRIAGE_WATCH_STATE/$w.out" 2>/dev/null | iconv -c -t UTF-8 | tr '\n\t\r' '   ' | tr -s ' ') && [ -n "${out// /}" ] || { printf '(no watch output)'; return 0; }
  printf '%s' "$out"
}

# triage_spent_ask <cause> <key> <slugs> <items> <capability key> <final slug> <what it found> [<closes>] -> the
# id of the one ask a spent cause gets: the one the last pass recorded in TRIAGE_SPENT_FILE, else the one it had
# when it left the spent set (TRIAGE_HELD_FILE) while that still holds it (triage_ask_held), else one posted now
# when its final item named a human-only action (<capability key> set) or it is a loop (<closes> set: its red came
# back after that many closes and its owner, <final slug>, triage_promote's cause item); nothing when neither or
# the post failed, so the next pass posts it. A recorded ask is kept whatever the key reads now, so a pass that
# cannot read capabilities.md never drops it. The
# post names `--blocker fleet-bench/triage:<family>` (red_family), so the reds of one family (an alert
# firing on 5 hosts) share one ask, each red joining it as a line of its context. An ask the human closed is
# not posted again while the cause stays: its answer went to a board row, its owner. A cause that clears
# leaves the file, so its next spell of red is asked again, unless its last ask still holds it (ar-6233).
# Both files are this machine's; that a family's question was answered is in the ask store, which every machine
# reads: post files none and prints no id while the row that answer filed is open, so none is recorded and a later
# pass asks once it closes (agent-ask README, "One ask per blocker").
# An ask agent-ask cannot show is kept, never posted twice. A post agent-ask routes instead of filing (an
# action becomes a sheet row) keeps the id "ask <id> stands for it" names, so no pass routes it twice.
triage_spent_ask() {
  local id ask fam err q
  id=$(awk -F'\t' -v c="$1" '$1 == c && $3 != "" { print $3; exit }' "$TRIAGE_SPENT_FILE" 2>/dev/null)
  if [ -z "$id" ]; then
    id=$(awk -F'\t' -v c="$1" '$1 == c && $2 != "" { print $2; exit }' "$TRIAGE_HELD_FILE" 2>/dev/null)
    if [ -n "$id" ] && ask=$($TRIAGE_ASK_CMD show "$id" 2>/dev/null) && [ -n "$ask" ]; then
      triage_ask_held "$ask" "$4" || id=''
    fi
  fi
  if [ -z "$id" ] && [ -n "$5${8:-}" ]; then
    fam=$(red_family "$2" "$1")
    # A red with no family of its own (red_family gave its cause hash) is named by its key, not the hash.
    q=${2#*: }
    if [ "$fam" = "$1" ]; then q="Red \"${q:0:56}\" needs"; else q="Reds of \"${fam:0:50}\" need"; fi
    err=$(scratch_mktemp) || return 0
    # No session owns it: a triage run by hand from a session would otherwise tie it to that session.
    if [ -n "${8:-}" ]; then
      # A loop: every close held for a while and the red came back, owner pass included. What is left is the
      # human's call on the check itself (its bound, window or what it counts) or a cause no fix reaches.
      id=$(env -u CLAUDE_CODE_SESSION_ID $TRIAGE_ASK_CMD post --file-answer --project "$KPI_BOARD" --blocker "fleet-bench/triage:$fam" \
        --context "Red \"${2#*: }\" (a red is a check the fleet reads as failing, and triage in fleet-bench queues agent fix items for each) came back after $8 closes in $TRIAGE_FIX_DAYS days ($3), then after $6, its one root-cause item on $TRIAGE_ESCALATE_MODEL. Triage queues it no more items: each close is in the queue record (fleet-bench reds), and the owner's note is below.
What $6 found: ${7:-nothing on its note}
What the watch says now: $(triage_watch_now "$2")" \
        --options "fix=the agent row this answer files changes the check itself (its bound, window or what it counts) or the cause $6 named, and says which on the row|wait=leave it red: triage asks no more, and its items start again once its $TRIAGE_FIX_DAYS-day window ages out|drop=the agent row this answer files retires the red (its watch or rule): it is not worth fixing" \
        --recommend 'fix' --why "fixes keep merging and the red keeps returning, so the check or its cause is what is wrong" \
        "$q a call: it came back after $8 fixes and a root-cause pass. Fix the check, wait or drop?" 2>"$err" </dev/null | tail -n 1)
    else
      id=$(env -u CLAUDE_CODE_SESSION_ID $TRIAGE_ASK_CMD post --file-answer --project "$KPI_BOARD" --blocker "fleet-bench/triage:$fam" \
        --context "Red \"${2#*: }\" (a red is a check the fleet reads as failing, and triage in fleet-bench queues agent fix items for each) outlasted $3, the last, $6, a root-cause pass on $TRIAGE_ESCALATE_MODEL, which found a step only you can take.
capability: $5
What $6 found: $7
What the watch says now: $(triage_watch_now "$2")" \
        --options "do=you take the $5 step $6 names; the agent row this answer files then checks the red cleared and fixes what is left|wait=leave it red: triage asks no more, and its fix items start again once their $TRIAGE_FIX_DAYS-day window ages out|drop=the agent row this answer files retires the red (its watch or check): it is not worth fixing" \
        --recommend 'do' --why "$6 found the cause, and only you can take its step ($5)" \
        "$q a step only you can take ($5): do it, wait or drop?" 2>"$err" </dev/null | tail -n 1)
    fi
    [[ "$id" =~ ^[A-Za-z0-9]+$ ]] || id=$(sed -nE '/[Aa]sk [A-Za-z0-9]+ stands for it/{s/.*[Aa]sk ([A-Za-z0-9]+) stands for it.*/\1/p;q;}' "$err")
    [[ "$id" =~ ^[A-Za-z0-9]+$ ]] || { say "triage: could not ask about the spent red $2: $(tail -n 1 "$err")"; id=''; }
  fi
  printf '%s' "$id"
}

TRIAGE_CANCEL_WHY='the red cleared or agents are trying it again (fleet-bench triage)'

# triage_spent_write <cause TAB key TAB ask lines> [routed rows]: the causes red now whose tries and escalation are
# spent, one a cause, as TRIAGE_SPENT_FILE; the reds_spent KPI counts it. Every triage pass that reads
# the queue rewrites it, so a cause that cleared or got a try back leaves it. A 4th column lists every key
# of the cause in [routed rows] (key column 1, cause column 5), \037 between them, else the line's own
# key: fleet-dispatch suggest told every other row of a cause "triage queues it" (ar-10761).
triage_spent_write() {
  mkdir -p "$(dirname "$TRIAGE_SPENT_FILE")" || return 0
  # The ask of a cause that left (it cleared, or its tries aged out so agents try again) needs the human
  # no longer: drop it while it is still pending, so Needs you never holds a red that needs nobody.
  local id left kept done=' '
  # An ask a cause still spent carries (one family's reds share one) stays, and a shared one is cancelled once.
  left=$(awk -F'\t' 'NR == FNR { if (NF) { now[$1] = 1; if ($3 != "") kept[$3] = 1 }; next } $3 != "" && !($1 in now) { print $1 "\t" $3 (($3 in kept) ? "\tkept" : "") }' <(printf '%s\n' "$1") "$TRIAGE_SPENT_FILE" 2>/dev/null)
  while IFS=$'\t' read -r _ id kept; do
    [ -n "$id" ] && [ -z "$kept" ] && [[ "$done" != *" $id "* ]] || continue
    done+="$id "
    grep -q '^status: pending' <<<"$($TRIAGE_ASK_CMD show "$id" 2>/dev/null)" || continue
    $TRIAGE_ASK_CMD drop "$id" "$TRIAGE_CANCEL_WHY" >/dev/null 2>&1 ||
      say "triage: could not drop the ask $id of a red that left"
  done <<<"$left"
  triage_held_write "$1" "$left"
  # A failed write says so and leaves no temp file; the old file then ages into reds_spent=?.
  awk -F'\t' -v OFS='\t' 'NR == FNR { if ($5 != "" && $5 != "-" && !s[$5 SUBSEP $1]++) m[$5] = ($5 in m ? m[$5] "\037" : "") $1; next } NF && !seen[$1]++ { print $1, $2, $3, ($1 in m ? m[$1] : $2) }' <(printf '%s\n' "${2:-}") <(printf '%s' "$1") > "$TRIAGE_SPENT_FILE.$$" && mv "$TRIAGE_SPENT_FILE.$$" "$TRIAGE_SPENT_FILE" \
    || { rm -f "$TRIAGE_SPENT_FILE.$$"; say "triage: could not write $TRIAGE_SPENT_FILE"; }
  triage_reds_write "${2:-}"
}

# triage_reds_write <routed rows>: TRIAGE_REDS_FILE, each key this pass read red and where board_upsert files it.
triage_reds_write() {
  local key pri to
  while IFS=$'\t' read -r key _ pri _; do
    [ -n "$key" ] || continue
    to=board; ! triage_shelved "$key" "$pri" || to=improvements
    printf '%s\t%s\n' "$key" "$to"
  done <<<"$1" > "$TRIAGE_REDS_FILE.$$" && mv "$TRIAGE_REDS_FILE.$$" "$TRIAGE_REDS_FILE" \
    || { rm -f "$TRIAGE_REDS_FILE.$$"; say "triage: could not write $TRIAGE_REDS_FILE"; }
}

# triage_held_write <spent lines> <left: cause TAB ask lines>: TRIAGE_HELD_FILE keeps the ask of each cause
# that left the spent set, stamped now, for triage_spent_ask to take again when the cause returns. A cause
# spent again drops its line (TRIAGE_SPENT_FILE has its ask), and a line older than TRIAGE_FIX_DAYS goes.
triage_held_write() {
  local f=$TRIAGE_HELD_FILE
  mkdir -p "$(dirname "$f")" || return 0
  { awk -F'\t' -v t="$(now)" 'NF && $2 != "" { print $1 "\t" $2 "\t" t }' <<<"$2"
    [ ! -s "$f" ] || awk -F'\t' -v cut="$(( $(now) - TRIAGE_FIX_DAYS * 86400 ))" \
      'NR == FNR { if (NF) drop[$1] = 1; next } !($1 in drop) && $3 >= cut' <(printf '%s\n%s\n' "$1" "$2") "$f"
  } > "$f.$$" && mv "$f.$$" "$f" || { rm -f "$f.$$"; say "triage: could not write $f"; }
}
