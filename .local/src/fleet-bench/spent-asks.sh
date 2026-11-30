# shellcheck shell=bash
# Sourced by fleet-bench: the ask a spent red gets (ar-6929) and the files that keep it. Uses its say, now,
# key_watch, TRIAGE_ASK_CMD, TRIAGE_SPENT_FILE, TRIAGE_HELD_FILE, TRIAGE_FIX_DAYS, TRIAGE_ASK_HOLD_SEC,
# TRIAGE_ESCALATE_MODEL and KPI_BOARD.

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
# ConvergenceDrift ask for every host it fires on), a watch's name, else the cause itself.
red_family() {
  local w
  if [[ "$1" == 'check(alert): '* ]]; then w=${1#'check(alert): '}; printf '%s' "${w%% *}"
  elif w=$(key_watch "$1"); then printf '%s' "$w"
  else printf '%s' "$2"; fi
}

# triage_spent_ask <cause> <key> <slugs> <items> <capability key> <final slug> <what it found> -> the id of the
# one ask a spent cause gets: the one the last pass recorded in TRIAGE_SPENT_FILE, else the one it had when
# it left the spent set (TRIAGE_HELD_FILE) while that still holds it (triage_ask_held), else one posted now
# when its final item named a human-only action (<capability key> set); nothing when it named none or the
# post failed, so the next pass posts it. A recorded ask is kept whatever the key reads now, so a pass that
# cannot read capabilities.md never drops it. The
# post names `--blocker fleet-bench/triage:<family>` (red_family), so the reds of one family (an alert
# firing on 5 hosts) share one ask, each red joining it as a line of its context. An ask the human closed is
# not posted again while the cause stays: its answer went to a board row, its owner. A cause that clears
# leaves the file, so its next spell of red is asked again, unless its last ask still holds it (ar-6233).
# An ask agent-ask cannot show is kept, never posted twice. A post agent-ask routes instead of filing (a
# physical action becomes a hold and a sheet row) keeps the id its hold names, so no pass routes it twice.
triage_spent_ask() {
  local id ask fam err q
  id=$(awk -F'\t' -v c="$1" '$1 == c && $3 != "" { print $3; exit }' "$TRIAGE_SPENT_FILE" 2>/dev/null)
  if [ -z "$id" ]; then
    id=$(awk -F'\t' -v c="$1" '$1 == c && $2 != "" { print $2; exit }' "$TRIAGE_HELD_FILE" 2>/dev/null)
    if [ -n "$id" ] && ask=$($TRIAGE_ASK_CMD show "$id" 2>/dev/null) && [ -n "$ask" ]; then
      triage_ask_held "$ask" "$4" || id=''
    fi
  fi
  if [ -z "$id" ] && [ -n "$5" ]; then
    fam=$(red_family "$2" "$1")
    # A red with no family of its own (red_family gave its cause hash) is named by its key, not the hash.
    q=${2#*: }
    if [ "$fam" = "$1" ]; then q="Red \"${q:0:56}\" needs"; else q="Reds of \"${fam:0:50}\" need"; fi
    err=$(mktemp) || return 0
    # No session owns it: a triage run by hand from a session would otherwise tie it to that session.
    id=$(env -u CLAUDE_CODE_SESSION_ID $TRIAGE_ASK_CMD post --project "$KPI_BOARD" --blocker "fleet-bench/triage:$fam" \
      --context "Red \"${2#*: }\" (a red is a check the fleet reads as failing, and triage in fleet-bench queues agent fix items for each) outlasted $3, the last, $6, a root-cause pass on $TRIAGE_ESCALATE_MODEL, which found a step only you can take.
capability: $5
What $6 found: $7" \
      --options "do=you take the $5 step $6 names; the agent row this answer files then checks the red cleared and fixes what is left|wait=leave it red: triage asks no more, and its fix items start again once their $TRIAGE_FIX_DAYS-day window ages out|drop=the agent row this answer files retires the red (its watch or check): it is not worth fixing" \
      --recommend 'do' --why "$6 found the cause, and only you can take its step ($5)" \
      "$q a step only you can take ($5): do it, wait or drop?" 2>"$err" </dev/null | tail -n 1)
    [[ "$id" =~ ^[A-Za-z0-9]+$ ]] || id=$(sed -nE '/hold human-[A-Za-z0-9]+/{s/.*hold human-([A-Za-z0-9]+).*/\1/p;q;}' "$err")
    rm -f "$err"
    [[ "$id" =~ ^[A-Za-z0-9]+$ ]] || { say "triage: could not ask about the spent red $2"; id=''; }
  fi
  printf '%s' "$id"
}

TRIAGE_CANCEL_WHY='the red cleared or agents are trying it again (fleet-bench triage)'

# triage_ask_held <agent-ask show output> <items> -> rc 0 while a returning cause's last ask holds it
# off the human: still pending, or cancelled by anyone but triage (TRIAGE_CANCEL_WHY) under
# TRIAGE_ASK_HOLD_SEC ago or while a queue item in <items> or an ask its reason names is still open.
# An answered ask holds nothing: its answer was tried, so a red back once more is a new question.
triage_ask_held() {
  local st at why tok words
  st=$(sed -n '/^status: /{s///p;q;}' <<<"$1")
  [ "$st" != pending ] || return 0
  [ "$st" = cancelled ] || return 1
  why=$(sed -n '/^closed_reason: /{s///p;q;}' <<<"$1")
  [ "$why" != "$TRIAGE_CANCEL_WHY" ] || return 1
  at=$(sed -n '/^closed_at: /{s///p;q;}' <<<"$1")
  # date -d '' reads as today's midnight, so a cancel with no stamp gets only the hold of its reason.
  [ -n "$at" ] && at=$(date -d "$at" +%s 2>/dev/null) && [ $(( $(now) - at )) -lt "$TRIAGE_ASK_HOLD_SEC" ] && return 0
  # A word with a hyphen (hc-1133, fix-ci-runner) is looked up as a slug in <items>, in one jq call; a
  # six-character word with a capital or a digit (mHHGUX) is asked of agent-ask, so a plain word costs
  # no call. A word missed here shortens the hold to TRIAGE_ASK_HOLD_SEC, never posts at once.
  words=$(grep -oE '[A-Za-z0-9]+(-[A-Za-z0-9]+)*' <<<"$why" | sort -u)
  jq -e --arg w "$words" '($w | split("\n") | map(select(contains("-")))) as $s
    | any(.[]; (.slug | IN($s[])) and (.state | IN("queued", "running", "review", "waiting")))' <<<"$2" >/dev/null 2>&1 && return 0
  for tok in $words; do
    [[ "$tok" =~ ^[A-Za-z0-9]{6}$ && "$tok" =~ [A-Z0-9] ]] || continue
    at=$($TRIAGE_ASK_CMD show "$tok" 2>/dev/null) || continue
    grep -qx 'status: pending' <<<"$at" && return 0
  done
  return 1
}

# triage_spent_write <cause TAB key TAB ask lines>: the causes red now whose tries and escalation are
# spent, one a cause, as TRIAGE_SPENT_FILE; the reds_spent KPI counts it. Every triage pass that reads
# the queue rewrites it, so a cause that cleared or got a try back leaves it.
triage_spent_write() {
  mkdir -p "$(dirname "$TRIAGE_SPENT_FILE")" || return 0
  # The ask of a cause that left (it cleared, or its tries aged out so agents try again) needs the human
  # no longer: cancel it while it is still pending, so Needs you never holds a red that needs nobody.
  local id left kept done=' '
  # An ask a cause still spent carries (one family's reds share one) stays, and a shared one is cancelled once.
  left=$(awk -F'\t' 'NR == FNR { if (NF) { now[$1] = 1; if ($3 != "") kept[$3] = 1 }; next } $3 != "" && !($1 in now) { print $1 "\t" $3 (($3 in kept) ? "\tkept" : "") }' <(printf '%s\n' "$1") "$TRIAGE_SPENT_FILE" 2>/dev/null)
  while IFS=$'\t' read -r _ id kept; do
    [ -n "$id" ] && [ -z "$kept" ] && [[ "$done" != *" $id "* ]] || continue
    done+="$id "
    $TRIAGE_ASK_CMD show "$id" 2>/dev/null | grep -q '^status: pending' || continue
    $TRIAGE_ASK_CMD cancel "$id" "$TRIAGE_CANCEL_WHY" >/dev/null 2>&1 ||
      say "triage: could not cancel the ask $id of a red that left"
  done <<<"$left"
  triage_held_write "$1" "$left"
  # A failed write says so and leaves no temp file; the old file then ages into reds_spent=?.
  printf '%s' "$1" | awk -F'\t' 'NF && !seen[$1]++' > "$TRIAGE_SPENT_FILE.$$" && mv "$TRIAGE_SPENT_FILE.$$" "$TRIAGE_SPENT_FILE" \
    || { rm -f "$TRIAGE_SPENT_FILE.$$"; say "triage: could not write $TRIAGE_SPENT_FILE"; }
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
