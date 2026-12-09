# shellcheck shell=bash
# fleet-bench lib/ledger.sh: The runner and launch ledger and the rule register: the ledger, asks, room and rules subcommands, with launch-table checks and each rule re-measured.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ask_rows -> a JSON array of pending asks in the order hub Home ranks them
# (hub_core::home::needs: what each holds times how long it waited), with the facts that score
# counted. Fails when hub could not read agent-ask, rather than report no asks.
ask_rows() {
  local needs
  needs=$($BENCH_NEEDS_CMD) || return 1
  jq -ce 'if any(.errors[]; test("agent-ask")) then error("agent-ask unreadable") else . end
    | [.needs[] | select(.kind == "ask")
       | {id, project, question: .text, recommend: (.recommend // ""), target,
          live: .score.session, phases_left: .score.phases, holds: .score.holds,
          age_h: (.score.age_min / 60)}]' <<<"$needs" 2>/dev/null
}

# asks_md <rows> -> the digest page, the same text in the terminal and in asks.md
asks_md() {
  local last="never"
  has_progress && last=$(jq -rs "$JQ_LIB"'max_by(.epoch) | .epoch | hm' <(progress_cat))
  jq -r --arg last "$last" '
    def age: if . < 48 then "\(floor)h" else "\(. / 24 | floor)d" end;
    def cell: gsub("\\|"; "\\|") | if length > 140 then .[0:140] + "..." else . end;
    def holds: if .holds == "" then "-" else .holds end;
    "# Pending asks",
    "",
    "\(length) pending. Sessions as sampled \($last). In hub Home'"'"'s order: what each holds (its session, plan phases left, queued items after it) times how long it waited; fields: the fleet-bench skill.",
    "",
    "## Blocking a live session",
    "",
    (map(select(.live)) | if length == 0 then "None." else
      "| Ask | Session | Age | Holds | Recommend | Question |", "|---|---|---|---|---|---|",
      (.[] | "| \(.id) | \(.target) | \(.age_h | age) | \(holds) | \(.recommend | if . == "" then "-" else . end) | \(.question | cell) |")
    end),
    "",
    "## No live session behind them",
    "",
    "Headless asks and asks whose session has ended. Answer, or cancel with `agent-ask cancel <id>` when it no longer applies.",
    "",
    (map(select(.live | not)) | if length == 0 then "None." else
      "| Ask | Project | Age | Holds | Recommend | Question |", "|---|---|---|---|---|---|",
      (.[] | "| \(.id) | \(.project) | \(.age_h | age) | \(holds) | \(.recommend | if . == "" then "-" else . end) | \(.question | cell) |")
    end)' <<<"$1"
}

# asks_line <rows> <top-n> <max-chars> -> one plain line (comms-standard): the count, the top
# few questions with their age and recommendation, as many as fit in max-chars (the first
# always), and where to see them all. Ids and session targets stay in asks.md; the line is
# read on a lock screen and in the briefing.
asks_line() {
  # bounded: a number, flag or timestamp
  jq -r --argjson k "$2" --argjson max "$3" '
    def age: if . < 48 then "\(floor)h" else "\(. / 24 | floor)d" end;
    # The first sentence is the question; the rest is context. A question is never cut:
    # one too long for the line is named by its "topic:" label (else its project) and id instead.
    def name: ((.question | capture("^(?<t>[^:?.!]{3,60}): ") | .t) // "a \(.project) question") + ", ask \(.id)";
    def q: .question | gsub("\\s+"; " ") | ((capture("^(?<s>.*?[?.!])( |$)") | .s) // .);
    def meta: " (\(.age_h | age)" + (if .recommend != "" then ", recommend \(.recommend)" else "" end) + ")";
    (map(select(.live)) | length) as $l
    | ((if length == 1 then "1 question waits on you" else "\(length) questions wait on you" end)
      + (if $l == 0 then ", none holding up a session" else ", \($l) holding up a session" end)
      + ". Top: ") as $head
    | ". List: fleet-bench asks." as $tail
    | def fits($l): ($head + ($l | join("; ")) + $tail | length) <= $max;
      reduce (.[:$k][] | [q + meta, name + meta]) as [$full, $short] ([];
        if fits(. + [$full]) then . + [$full] elif length == 0 or fits(. + [$short]) then . + [$short] else . end)
    | $head + join("; ") + $tail' <<<"$1"
}

# The page for these asks is hub's (`hub needs --page` in hub-needs-page.service, after every fleet-state pass).
cmd_asks() {
  local mode="${1:-}" rows out
  case "$mode" in ""|--write) ;; *) say "usage: fleet-bench asks [--write]"; return 2 ;; esac
  if ! rows=$(ask_rows); then
    say "hub needs failed or could not read agent-ask"
    return 1
  fi
  [ -n "$mode" ] || { asks_md "$rows"; return 0; }
  mkdir -p "$BENCH_SCORECARD_DIR" || return 1
  out="$BENCH_SCORECARD_DIR/asks.md"
  asks_md "$rows" > "$out.tmp" && mv "$out.tmp" "$out" || return 1
  [ "$(jq length <<<"$rows")" = 0 ] && return 0
  # --write is the morning briefing's step: one item of at most 160 chars, so the top one
  # (channels.toml: a briefing item is 160).
  asks_line "$rows" 1 160
}

# headless_launches DIR... -> file:line of every executable line that starts a headless
# claude, opencode, codex or agy outside agentctl-run, or calls a model's HTTP API (an OpenAI-style chat/completions or
# Anthropic /v1/messages URL, a /systemone decision URL, or a chat body with a "model" key and a "messages" list on one line,
# for a caller that reads its URL from config) with no registered agent at all. Comments, echo
# lines, docs, yaml and tests are not call sites, and agent-run's harnesses are the launcher itself.
# git grep honours .gitignore, so 1.8G of build output under .local/src is never read;
# it works on a plain directory too. runner_contract.bats calls this through
# `ledger --launches`, so there is one scan.
headless_launches() {
  local d
  for d in "$@"; do
    [ -d "$d" ] || continue
    (cd "$d" && git grep --no-index --exclude-standard -nIiP \
      '\b(claude|claude_bin)\b[^|#]* (-p|--print)( |$|")|\bopencode run\b|\bagy\b[^|#]* -p( |$|")|\b(codex|codex_bin)\b[^|#]* exec( |$|")|[A-Za-z0-9_}]/(v1/)?chat/completions|[A-Za-z0-9_}]/v1/messages\b|[A-Za-z0-9_}]/(v1/)?systemone\b|"model"[[:space:]]*:[^|#]*"messages"[[:space:]]*:[[:space:]]*\[' \
      -- . ':!*.md' ':!*.yaml' ':!*.yml' ':!tests/**' ':!**/tests/**') \
      | sed "s|^|${d%/}/|"
  done | grep -vE '^[^:]+:[0-9]+:[[:space:]]*(#|echo )' | grep -v '/agent-run/harnesses/'
}

# launch_rows -> the file each row of PIPELINES.md's "Model calls outside agentctl-run" table
# names (the first backticked word of its File cell), sorted; exit 2 with no such table.
launch_rows() {
  [ -r "$LEDGER_PIPELINES" ] || { say "no launch table: cannot read $LEDGER_PIPELINES"; return 2; }
  awk '/^## /{ on = (index($0, "## Model calls outside agentctl-run") == 1); found = found || on; next }
    on && /^\| `/ { split($0, c, "`"); print c[2] }
    END { exit !found }' "$LEDGER_PIPELINES" | sort -u
  [ "${PIPESTATUS[0]}" = 0 ] \
    || { say "no launch table: $LEDGER_PIPELINES has no '## Model calls outside agentctl-run' section"; return 2; }
}

# launch_files -> each file under LEDGER_SRC with a headless launch line, once, sorted
launch_files() {
  local src
  IFS=: read -ra src <<<"$LEDGER_SRC"
  headless_launches "${src[@]}" | cut -d: -f1 | sort -u
}

# launches_unlisted -> one line per launch file (launch_files) with no launch_rows row (by file
# name, as the table names them, or for a lib of a tool folder, .local/src/<tool>/lib/, by the tool's name), and per row no launch file has that name; exit 1 on any, 2 with
# no table. The rows are the per-file allowlist of launches outside agentctl-run.
launches_unlisted() {
  local rows
  rows=$(launch_rows) || return 2
  launch_files | awk 'NR == FNR { if ($0 != "") row[$0] = 1; next }
    $0 != "" { b = $0; sub(/.*\//, "", b); t = ""; if (match($0, /\/\.local\/src\/[^\/]+\/lib\//)) t = substr($0, RSTART + 12, RLENGTH - 17); seen[b] = 1; if (t != "") seen[t] = 1; if (!(b in row) && !(t != "" && (t in row))) { print "launch with no PIPELINES.md row: " $0; bad = 1 } }
    END { for (k in row) if (!(k in seen)) { print "PIPELINES.md row with no launch: " k; bad = 1 }; exit bad }' <(printf '%s\n' "$rows") -
  return "${PIPESTATUS[1]}"   # awk's word: an empty scan exits 1 from its grep -v, and that is no fault
}

# board_reading -> "<open> <days>" for the active profile's agent boards (BENCH_BOARD_CMD
# feeds every profile; BENCH_PROFILE overrides the profile `notes config` names). One profile is the
# unit dispatch pulls from, so a second profile's boards do not add to it, and a project with
# automation off is left out. open counts the open and started agent-lane rows on the board. days is the board's weight over the weight its agent rows closed with a PR
# shipped a day across the feed's done window (BOARD_SHIP_DAYS), one decimal: the days the fleet
# takes to clear the board at its current rate. The rate is floored at one weight a day, so a board
# that shipped nothing in the window reads its whole weight in days and trips, not a quiet ?. ? for
# a field that cannot be read.
board_reading() {
  bench_profile || { echo '? ?'; return; }
  # bounded: a numeric setting
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -er --arg p "$BENCH_PROFILE" --argjson days "$BOARD_SHIP_DAYS" "$JQ_LIB"'
    (.done // []) as $done
    | .rows | if type == "array" then . else error("no rows") end
    | map(select(on_board($p))) as $on
    | ([$on[].weight // 0] | add // 0) as $w
    | ([$done[] | select(agent_row($p) and ((.prs // []) | length > 0)) | .weight // 0] | add // 0) as $s
    | "\($on | length) \($w / ([$s / $days, 1] | max) | round1)"' \
    2>/dev/null || echo '? ?'
}

# intake_room -> one line, board_days against board_days_max in KPI_THRESHOLDS, then the board's row
# count; 1 when board_days is past it. Information only: nothing holds a filer on it.
# The board is all planned work, so no threshold is set and no threshold is no limit; dispatch not
# pulling is the queue-starved and sprint-stalled watches' alert.
intake_room() {
  local n d max rows
  read -r n d < <(board_reading)
  [ "$n" = '?' ] && { echo "room: board_days ?, the board feed is unreadable"; return 0; }
  rows="board_open $n"
  max=$(kpi_lines | sed -n 's/^board_days_max=//p' | tail -1)
  if [ -z "$max" ]; then echo "room: board_days $d, $rows, no board_days_max"; return 0; fi
  if awk -v n="$d" -v m="$max" 'BEGIN { exit !(n > m) }'; then
    echo "full: board_days $d past board_days_max $max, $rows"; return 1
  fi
  echo "room: board_days $d of board_days_max $max, $rows"
}

# ledger_roster -> the roster's key=value lines, read from the confs and the source tree alone,
# so CI can count a checkout (the ledger workflow): `--check` reads only these. A timer is
# counted where `agentctl reload` writes one, a switched-on oneshot with a SCHEDULE; reload
# removes any other, so the live timer dir holds the same count once reloaded.
ledger_roster() {
  local c n_conf=0 n_on=0 n_bad=0 n_call=0 n_timer=0 sd="" name
  proof_lib && sd=$(proof_state_dir)
  for c in "$LEDGER_CONF_DIR"/*.conf; do
    [ -e "$c" ] || continue
    # A KIND=call agent is a model call its caller starts, not a runner: no unit, no timer.
    grep -qE '^KIND=["'"'"']?call' "$c" && { n_call=$((n_call + 1)); continue; }
    n_conf=$((n_conf + 1))
    runner_off "$c" && continue
    n_on=$((n_on + 1))
    grep -qE '^KIND=["'"'"']?oneshot' "$c" && grep -qE '^SCHEDULE=["'"'"']?[^"'"'"' ]' "$c" && n_timer=$((n_timer + 1))
    name=$(scheduled_runner "$c") || continue
    [ -n "$sd" ] && grep -qE '^(FAILED|STALLED)' "$sd/$name/last-outcome" 2>/dev/null && n_bad=$((n_bad + 1))
  done
  echo "runners=$n_conf"
  echo "runners_on=$n_on"
  echo "runners_bad=$n_bad"
  echo "agents_call=$n_call"
  echo "timers=$n_timer"
  echo "launches_direct=$(launch_files | wc -l)"
}

# ledger_counts -> key=value lines: the roster, then the fleet's live counts. Its sections read on
# their own, so they run at once in one read cache and print in this order (ar-4590: serial, the
# kpi call took 345 s at load 13).
# The chain section counts now, except under `kpi --check` (KPI_CHECK_CHAIN set): that probe read the pass's
# chain count itself (KPI_CHECK_COUNTS, from chain_snapshot) so it can say when it could not, and its
# section prints that, or nothing for an ERE that names no chain KPI (ar-7464).
ledger_counts() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads ledger_counts; return; }
  local t PAR PAR_PIDS s
  t=$(now)
  par_open || return 1
  par_go 1 ledger_proof "$t"
  par_go 2 ledger_asks
  par_go 3 ledger_board
  par_go 4 ledger_points "$t"
  par_go 5 ledger_local "$t"
  par_go 6 ledger_systems
  if [ -n "${KPI_CHECK_CHAIN+x}" ]; then par_go 7 printf '%s' "${KPI_CHECK_COUNTS:+$KPI_CHECK_COUNTS$'\n'}"; else par_go 7 chain_counts "$t"; fi
  par_wait
  for s in 1 2 3 4 5 6 7; do cat "$PAR/$s"; done
}

# ledger_proof <now> -> the roster, verdict_words and failed_unexplained
ledger_proof() {
  local t=$1 sd=""
  ledger_roster
  proof_lib && sd=$(proof_state_dir)
  # awk, not cat: last-outcome has no trailing newline, so cat runs every verdict into one word
  echo "verdict_words=$([ -n "$sd" ] && awk '{print $1}' "$sd"/*/last-outcome 2>/dev/null | sort -u | grep -c .)"
  # proof_report writes "why: unrecorded" on a FAILED, STALLED or BLOCKED line its runner gave no
  # reason for; this counts those of the last 24h (local times, compared as text)
  if [ -n "$sd" ]; then
    echo "failed_unexplained=$(awk -v s="$(date -d "@$((t - 86400))" +%FT%T)" \
      'substr($1, 2, 19) > s && / outcome=(FAILED|STALLED|BLOCKED) / && / why: unrecorded$/' "$sd"/*/activity.log 2>/dev/null | grep -c .)"
  else
    echo "failed_unexplained=?"
  fi
}

# ledger_asks -> asks_pending and asks_stale
ledger_asks() {
  local rows
  if rows=$(ask_rows 2>/dev/null); then
    # bounded: a numeric setting
    jq -r --argjson d "$ASK_STALE_DAYS" '"asks_pending=\(length)", "asks_stale=\(map(select(.age_h > $d * 24)) | length)"' <<<"$rows"
  else
    echo "asks_pending=?"; echo "asks_stale=?"
  fi
}

# ledger_board -> board_open and board_days
ledger_board() {
  local board_open board_days
  read -r board_open board_days < <(board_reading)
  echo "board_open=$board_open"
  echo "board_days=$board_days"
}

# ledger_points <now> -> points_per_pr: Claude weekly points per landed PR, the plans' real price;
# other sources bill in other units
ledger_points() {
  local j
  j=$(sources_json "$1" 2>/dev/null) || j=
  echo "points_per_pr=$(jq -er '[.sources[] | select(.kind == "claude" and .points != null)]
    | (map(.landed // 0) | add // 0) as $n | if $n > 0 then (map(.points // 0) | add) / $n * 100 | round / 100 else "?" end' <<<"$j" 2>/dev/null || echo '?')"
  # the fewest days any of those sources' points cover, when under the window: the number is a partial window
  jq -er '[.sources[] | select(.kind == "claude" and .points != null and .points_short) | .points_days]
    | if length > 0 then "points_per_pr_short_days=\(min)" else empty end' <<<"$j" 2>/dev/null || :
}

# ledger_local <now> -> loop_dark, lesson_held_share and the worktree counts
ledger_local() {
  local t=$1
  # loop_dark: the dark episodes still firing; `fleet-bench loop` lists every episode, cleared ones too
  loop_episodes "$t" $((t - LOOP_WINDOW_S)) | jq -sr '"loop_dark=\(map(select(.dark and .open)) | length)"'
  # lesson_held_share: of the lessons with a sig whose before and after windows are both read, the share
  # that held (session-outcomes lessons); ? when none has a verdict yet or the cache cannot be read
  echo "lesson_held_share=$($BENCH_LESSONS_CMD 2>/dev/null | jq -er '(.held + .recurring) as $n
    | if $n > 0 then .held / $n * 100 | round / 100 else "?" end' 2>/dev/null || echo '?')"
  # worktrees_held, worktrees_held_over_7d: trees held with nobody in them, and those idle past 7 days, from
  # the newest worktree-gc row; ? with no row, one older than WORKTREE_GC_STALE_H, or one dated in the future
  # bounded: a number, flag or timestamp; a numeric setting
  jq -nrR --argjson t "$t" --argjson h "$WORKTREE_GC_STALE_H" '
    ([inputs] | last // "" | try fromjson catch null) as $r
    | if ($r | type) == "object" and ($r.epoch | numbers) != null and $r.epoch > $t - $h * 3600 and $r.epoch <= $t + 3600
      then "worktrees_held=\($r.held // "?")", "worktrees_held_over_7d=\($r.held_over_7d // "?")"
      else "worktrees_held=?", "worktrees_held_over_7d=?" end' < <(tail -n 1 "$WORKTREE_GC_LOG" 2>/dev/null)
}

# ledger_systems -> systems_no_skill: registry systems no skill's metadata.system names (skill-drift
# --systems); report-only, so it is outside the chain (no watch reads it) and improve never picks it
ledger_systems() {
  echo "systems_no_skill=$($BENCH_SYSTEMS_CMD 2>/dev/null | jq -er '.no_skill | arrays | length' 2>/dev/null || echo '?')"
}

# ledger_base <key> -> the baseline count for <key>: its last `key=N` line plus each `key+=N` or
# `key-=N` line after it (format: the baseline's header). The file is merge=union, so two PRs that
# each add a line keep both, and a delta must carry its date and name so no two read alike for union
# to fold into one; two PRs that each rewrote `runners=34` to 35 conflicted (ar-4471). Prints the raw value when the absolute line is not a number, and `bad delta: <line>`
# for a delta with no date, so the caller fails either.
ledger_base() {
  awk -v k="$1" '
    index($0, k "=") == 1 { base = substr($0, length(k) + 2); sum = 0; next }
    $0 ~ ("^" k "[+-]=") {
      if ($0 !~ ("^" k "[+-]=[0-9]+ [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [^ ]")) { print "bad delta: " $0; bad = 1; exit }
      n = substr($1, length(k) + 3) + 0
      sum += (substr($1, length(k) + 1, 1) == "+") ? n : -n
    }
    END { if (bad) exit; if (base ~ /^[0-9]+$/) print base + sum; else print base }' "$LEDGER_BASELINE"
}

# ledger_check <counts> -> one line per gated count over the baseline, then launches_unlisted's
# lines; exit 1 if any, 2 if no baseline or no launch table
ledger_check() {
  local k cur base bad=0
  [ -r "$LEDGER_BASELINE" ] || { say "no ledger baseline at $LEDGER_BASELINE"; return 2; }
  for k in $LEDGER_GATED; do
    cur=$(sed -n "s/^$k=//p" <<<"$1"); cur=${cur//[[:blank:]]/}   # BSD wc pads its count
    base=$(ledger_base "$k")
    # A missing or non-numeric value fails: `[ "" -gt 8 ]` errors and reads as not grown.
    [[ $base =~ ^[0-9]+$ ]] || { say "baseline has no number for $k: '$base'"; bad=1; continue; }
    [[ $cur =~ ^[0-9]+$ ]] || { say "no single count for $k: '$cur'"; bad=1; continue; }
    if [ "$cur" -gt "$base" ]; then
      echo "$k grew: $cur > baseline $base"
      bad=1
    fi
  done
  launches_unlisted
  case $? in 0) ;; 1) bad=1 ;; *) return 2 ;; esac
  return "$bad"
}

cmd_ledger() {
  local counts
  case "${1:-}" in
    --launches) shift; headless_launches "$@"; return 0 ;;
    --check) ledger_check "$(ledger_roster)"; return ;;
    --unlisted) launches_unlisted; return ;;
  esac
  counts=$(ledger_counts)
  case "${1:-}" in
    --json) jq -Rn '[inputs | split("=") | {key: .[0], value: (.[1] | tonumber? // .)}] | from_entries' <<<"$counts" ;;
    "") echo "$counts" ;;
    *) say "ledger: unknown option $1"; return 2 ;;
  esac
}

# rules_enforcer <enforced_by> -> none (empty), review, ok, bad or dead: `<kind>:<path>[::<test name>]`
# resolved against the disk: an absolute path or one under `~`, and the name as written in an `@test "<name>"` line,
# or in a `.rs` file a `fn <name>(` line (a Rust test, ar-8052; the bare fn name, matched as a whole word).
rules_enforcer() {
  local v="$1" path name=""
  [ -n "$v" ] || { echo none; return; }
  [ "$v" != review ] || { echo review; return; }
  case "$v" in test:*|hook:*|ci:*) ;; *) echo bad; return ;; esac
  path="${v#*:}"
  if [ "${v%%:*}" = test ] && [[ "$path" == *::* ]]; then name="${path#*::}" path="${path%%::*}"; [ -n "$name" ] || { echo bad; return; }; fi
  [ -n "$path" ] || { echo bad; return; }
  path="${path/#\~/$HOME}"
  [[ "$path" == /* ]] || { echo bad; return; }
  [ -f "$path" ] || { echo dead; return; }
  [ -n "$name" ] || { echo ok; return; }
  if [[ "$path" == *.rs ]]; then
    [[ "$name" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] && grep -qE -- "(^|[^A-Za-z0-9_])fn[[:space:]]+${name}[[:space:]]*[(<]" "$path"
  else
    grep -qF -- "@test \"$name\"" "$path"
  fi
  if [ $? = 0 ]; then echo ok; else echo dead; fi
}

# rules_src_tip <top> -> the ref a checkout's tracked sources are read at, empty for its working tree: the
# HEAD of origin, or of the repo's one remote when it has no origin (home-config's only remote on a worker
# is forgejo, so forgejo/HEAD); origin wins when it exists, even with no HEAD. The default branch's tip, never the checked-out branch's upstream, so text
# committed here and not yet merged reads stale (ar-6241). A remote with no HEAD, or several remotes and
# no origin, says so on stderr and gives the working tree.
rules_src_tip() {
  local top=$1 remotes remote=origin
  remotes=$(git -C "$top" remote) || return 0
  [ -n "$remotes" ] || return 0
  if ! grep -qx origin <<<"$remotes"; then
    # No wc -l: BSD wc pads its count, so the mac-mini would read one remote as several.
    [[ $remotes != *$'\n'* ]] || { echo "fleet-bench rules: $top has the remotes ${remotes//$'\n'/, } and none is origin, so its working tree is read" >&2; return 0; }
    remote=$remotes
  fi
  if git -C "$top" rev-parse -q --verify "refs/remotes/$remote/HEAD" >/dev/null; then echo "$remote/HEAD"
  else echo "fleet-bench rules: $top has $remote but no $remote/HEAD, so its working tree is read; git -C $top remote set-head $remote -a fixes it" >&2
  fi
}

# rules_source <path> <dir> -> REPLY: the file whose text is <path>'s rule text, empty when there is
# none (the source is absent, or a directory); REPLY, not stdout, so RULES_SRC_REF outlives the call.
# A file tracked in a git checkout is its tip's copy (rules_src_tip), written under <dir>: an empty
# file when the tip does not have it (gone from the remote, or committed here and not yet merged),
# so its anchors read stale until it is. rc 1 when that copy cannot be written. An untracked or
# ignored file, or one outside a checkout, is itself, and so is any file of a repo with no tip, as
# project-stage-check reads one (stages.md). The caller declares RULES_SRC_REF (repo -> ref).
rules_source() {
  local real top rel ref type=
  REPLY=
  real=$(readlink -f -- "$1" 2>/dev/null) && [ ! -d "$real" ] || return 0
  if top=$(git -C "$(dirname -- "$real")" rev-parse --show-toplevel 2>/dev/null) && [ -n "$top" ]; then
    [ -n "${RULES_SRC_REF[$top]+x}" ] || RULES_SRC_REF[$top]=$(rules_src_tip "$top")
    ref=${RULES_SRC_REF[$top]} rel=${real#"$top"/}
    [ -z "$ref" ] || type=$(git -C "$top" cat-file -t "$ref:$rel" 2>/dev/null)
    if [ -n "$ref" ] && { [ "$type" = blob ] || git -C "$top" ls-files --error-unmatch -- "$rel" >/dev/null 2>&1; }; then
      REPLY=$(mktemp "$2/src.XXXXXX") || { REPLY=; return 1; }
      [ "$type" != blob ] || git -C "$top" cat-file blob "$ref:$rel" > "$REPLY" || { REPLY=; return 1; }
      return 0
    fi
  fi
  [ ! -f "$real" ] || REPLY=$real
}

# rules_shared_heads -> each plain command that heads two or more measures' pipelines (`<head> | <filter>`), one a line.
# 13 hook rows each ran the same 3 to 9 s `agentctl-session-outcomes worst --by hook`, and the Stack read took 105 s (ar-7784).
rules_shared_heads() {
  local cmd head
  jq -r '.measure // empty | gsub("\n"; " ")' "$RULES_REGISTER" | while IFS= read -r cmd; do
    head=${cmd%% | *}
    [ "$head" != "$cmd" ] && [[ $head =~ ^[[:alnum:]\ _./~=:,-]+$ ]] && printf '%s\n' "$head"
  done | sort | uniq -d
}

# rules_measure <cmd> -> rules_states' `value` the last line it printed, returning its exit (124: timed out), its stderr in rules_states'
# $err. A shared head (rules_shared_heads) runs once a read, kept under $srcs in rules_states' `heads`, and each row's
# filter reads its output; the head's stderr comes first, as in the one pipeline, so a rate limit it hit still reads.
rules_measure() {
  local cmd=$1 head=${1%% | *} out hrc rc
  if [ -z "$shared_read" ]; then
    shared_read=1
    while IFS= read -r out; do shared[$out]=1; done < <(rules_shared_heads)
  fi
  if [ -z "$head" ] || [ -z "${shared[$head]+x}" ]; then
    value=$(timeout "$RULES_MEASURE_TIMEOUT" bash -c "$cmd" 2>"$err" </dev/null | tail -1; exit "${PIPESTATUS[0]}")
    return
  fi
  if [ -z "${heads[$head]+x}" ]; then
    out="$srcs/head.${#heads[@]}"
    timeout "$RULES_MEASURE_TIMEOUT" bash -c "$head" >"$out" 2>"$out.err" </dev/null
    heads[$head]="$? $out"
  fi
  read -r hrc out <<<"${heads[$head]}"
  value=$(timeout "$RULES_MEASURE_TIMEOUT" bash -c "${cmd#* | }" <"$out" 2>"$srcs/filter.err" | tail -1; exit "${PIPESTATUS[0]}")
  rc=$?
  cat "$out.err" "$srcs/filter.err" >"$err"
  [ "$hrc" != 124 ] || { value=; return 124; }
  return "$rc"
}

# rules_states -> each register row, one JSON object a line, with form, anchored, value, limited, err, holds, moved, dead, restates, state.
rules_states() {
  [ -s "$RULES_REGISTER" ] || return 0
  local src anchor cmd enf value anchored limited err enforcer why rc text srcs shared_read=
  local -A RULES_SRC_REF=() texts=() shared=() heads=()
  err=$(mktemp) || return 1
  srcs=$(mktemp -d) || { rm -f "$err"; return 1; }
  while IFS=$'\x1f' read -r src anchor cmd enf; do
    src="${src/#\~/$HOME}"
    # Keyed with a leading @, so a row with no source is a key too.
    if [ -z "${texts[@$src]+x}" ]; then
      rules_source "$src" "$srcs" || { echo "fleet-bench rules: cannot copy $src from its origin tip" >&2; exit 1; }
      texts[@$src]=$REPLY
    fi
    text=${texts[@$src]}
    if [ -z "$text" ]; then anchored=null
    elif grep -qF -- "$anchor" "$text"; then anchored=true
    else anchored=false
    fi
    value="" limited=false why=""
    if [ -n "$cmd" ]; then
      rules_measure "$cmd"; rc=$?
      # A counting measure prints 0 when GitHub did not answer, so its number goes too.
      if grep -qiE 'rate limit.*HTTP (403|429)' "$err" \
        || grep -i 'github\.com' "$err" | grep -qiE "$RULES_UNANSWERED_RE"; then
        limited=true value=
      fi
      if [ "$rc" = 124 ]; then why="timed out after ${RULES_MEASURE_TIMEOUT}s"
      else why=$(grep . "$err" | tail -1 | tr -d '\037' | cut -c1-200)
      fi
    fi
    enforcer=$(rules_enforcer "$enf")
    printf '%s\x1f%s\x1f%s\x1f%s\x1f%s\n' "$anchored" "$value" "$limited" "$enforcer" "$why"
  done < <(jq -r '[.source, .anchor, (.measure // ""), (.enforced_by // "")] | map(gsub("\n"; " ")) | join("\u001f")' "$RULES_REGISTER") |
    jq -cRn --slurpfile rows "$RULES_REGISTER" --arg globals "$RULES_GLOBAL_SOURCES" '
      def norm: ascii_downcase | gsub("[^a-z0-9]+"; " ") | gsub("^ +| +$"; "");
      def home: sub("^~"; env.HOME);
      ($globals | split(":") | map(select(. != "") | home)) as $gl
      | ([$rows[] | select((.source // "" | home) | IN($gl[])) | (.anchor // "" | norm) | select(length >= 20)]) as $ganchors
      | [inputs | split("\u001f")] as $seen
      | range($rows | length) as $i
      | $rows[$i] + {anchored: ($seen[$i][0] | fromjson), value: ($seen[$i][1] | tonumber? // null), limited: ($seen[$i][2] == "true"), enforcer: $seen[$i][3], err: ($seen[$i][4] // "")}
      | (.max != null or .min != null) as $bounded
      | (.source // "") as $raw | ($raw | sub("^~"; env.HOME)) as $src
      | .form = (.form // (if ($raw | test("\\.md$")) then "rule" else "mechanism" end))
      | .enforcer = (if .enforcer == "none" and .form == "mechanism" then "self" else .enforcer end)
      | .enforcer = (if .enforcer == "none" then "missing" else .enforcer end)
      | .limited = (.limited and .value == null)
      | .dead = (.measure != null and .value == null and (.limited | not))
      | .err = (if .dead then .err else "" end)
      | ((.measure // "") | gsub("\\$\\{HOME\\}|\\$HOME"; "~") | gsub("~"; env.HOME)) as $reads
      | .restates = ($bounded and $raw != "" and .measure != null
          and (.measure | test("\\bwc\\b|grep -c|\\bstat\\b|\\bfind\\b") | not) and ($reads | contains($src)))
      | .layer = (if ($src | IN($gl[])) then
            (if .applies == "all" then ""
             elif (.applies | type) == "array" then
               (if (.applies | unique | length) >= 2 and all(.applies[]; type == "string" and . != "") then ""
                else "applies lists \(.applies | unique | length) distinct repo(s); a rule for fewer than 2 belongs in that repo'"'"'s own file" end)
             else "names no applies: give \"all\" or the repos that need it" end)
          elif .form == "rule" and ((.layer_waiver // "") == "") and ((.anchor // "" | norm) as $a | ($a | length) >= 20 and any($ganchors[]; . as $g | ($a | contains($g)) or ($g | contains($a))))
          then "restates a global row; keep the global one and link to it, or give layer_waiver the reason this file must stand alone"
          else "" end)
      | .holds = (if $bounded and .value != null
          then ((.max == null or .value <= .max) and (.min == null or .value >= .min)) else null end)
      | .moved = (.holds != null and .holds != (.confidence != "low"))
      | .state = (if .anchored == false then "stale" elif .anchored == null or .limited then "absent"
          elif .dead then "dead" elif .restates then "restates" elif .moved then "moved"
          elif .layer != "" then "layer"
          elif .enforcer | IN("missing", "bad", "dead") then "enforcer" else "ok" end)'
  local rc=$?
  rm -rf "$err" "$srcs"
  return "$rc"
}

# rules_problems <states array> -> one line per row --check fails on: its `state`, which Stack shows too.
rules_problems() {
  jq -r 'def rules_gate_problem:
      (.id) as $id
      | if ((.asked_by // "") | test("^(ask:[A-Za-z0-9_-]+|human:.{8,}|agent:.{2,})$") | not)
        then "gate asked_by: \($id): \(.asked_by // "missing") is not ask:<id>, human:<their words or the rule that says it> or agent:<PR or incident>"
        elif .routes == "human" and (.asked_by | startswith("agent:")) then
          if (.remove_item // "") == "" or (.remove_by // "") == "" then
            "agent route: \($id): it routes work to the human and an agent added it; remove it, get the human'"'"'s ask, or name the item that removes it (remove_item, remove_by)"
          elif .remove_by < $today then "agent route: \($id): its removal by \(.remove_item) was due \(.remove_by); delete the gate"
          else empty end
        else empty end,
      (if (.added // "") | (try (strptime("%Y-%m-%d") | mktime | strftime("%Y-%m-%d")) catch "") as $d | $d == "" or . != $d
        then "gate added: \($id): \(.added // "missing") is not the YYYY-MM-DD the gate first merged, which rules --new reads" else empty end);
    .[] | (.source | split("/") | last) as $f
    | if .state == "stale" then "stale: \($f): \(.anchor)"
      elif .state == "dead" then "dead measure: \($f): \(.anchor)\(if .err != "" then " (\(.err))" else "" end)"
      elif .state == "restates" then "restates: \($f): \(.anchor): its bound is a copy of the number its measure reads from \($f); drop max/min, the reading is the number"
      elif .state == "moved" then "moved: \($f): \(.anchor): \(.value) against \(if .max != null then "max \(.max)" else "min \(.min)" end), recorded \(.confidence)"
      elif .state == "layer" then "layer: \($f): \(.anchor): \(.layer)"
      else empty end,
    (select(.enforcer | IN("missing", "bad", "dead")) | select(.anchored != null) | "enforcer: \($f): \(.anchor): " + (
      if .enforcer == "missing" then "names no enforced_by; give test:<path>, hook:<path>, ci:<path>, or review when only a reader holds it"
      elif .enforcer == "bad" then "enforced_by \(.enforced_by) is not review, test:<path>[::<test name>], hook:<path> or ci:<path>"
      else "enforced_by \(.enforced_by) does not resolve: no such file, or the test name is not in it" end)),
    (select(.form | IN("rule", "mechanism") | not) | "form: \($f): \(.anchor): \(.form) is neither rule nor mechanism"),
    (select(.id != null) | rules_gate_problem)' --arg today "$(date -u +%F)" <<<"$1"
}

# rules_prose_problems <states array> -> the line --check fails on when the rule rows that name no check
# but `review` are not exactly the RULES_PROSE_BASELINE count: more means a rule landed with no check, fewer
# means the baseline is slack and the next prose row would hide in it, so it is lowered with the row.
rules_prose_problems() {
  local n base
  n=$(jq 'map(select(.form == "rule" and .enforced_by == "review")) | length' <<<"$1")
  base=$(sed -n 's/^review=\([0-9][0-9]*\)$/\1/p' "$RULES_PROSE_BASELINE" 2>/dev/null | tail -1)
  if [ -z "$base" ]; then
    [ "$n" -eq 0 ] || echo "prose-only: $n rule rows name no check but review, and $RULES_PROSE_BASELINE has no review=N line"
  elif [ "$n" -gt "$base" ]; then
    echo "prose-only: $n rule rows name no check but review, over the baseline $base; give the new row a test, hook or ci enforcer"
  elif [ "$n" -lt "$base" ]; then
    echo "prose-only: $n rule rows name no check but review, under the baseline $base; lower review= in $RULES_PROSE_BASELINE to $n"
  fi
}

# rules_lesson_problems -> one line per lesson the dream sweep found RULES_LESSON_SEEN times or more whose
# enforced_by marker is neither a test, hook or ci that resolves nor an explicit `review` (a lesson no check can
# hold says so in writing, so the lesson is not silently one more prose rule). No lessons dir or CLI is no problem.
rules_lesson_problems() {
  local lessons="${RULES_LESSONS_CMD:-$(dirname "$0")/lessons}" dir at seen enf title
  dir="${RULES_LESSONS_DIR:-$(store_dir lessons)}" || { echo "lesson: no lessons store in the registry (store_dir lessons), so no lesson was checked"; return 0; }
  [ -d "$dir" ] && [ -x "$lessons" ] || return 0
  while IFS=$'\t' read -r at seen enf title; do
    [ "$enf" != - ] || enf=
    [ "$(rules_enforcer "$enf")" != ok ] && [ "$enf" != review ] || continue
    echo "lesson: ${at##*/}: seen $seen times, enforced_by ${enf:-missing}; add <!-- enforced_by:test:<path> --> (or hook:, ci:) once a check holds it: $title"
  done < <("$lessons" seen --min "$RULES_LESSON_SEEN" "$dir")
}

# rules_summary <states array> -> the counts, key=value.
rules_summary() {
  jq -r 'def n($k; $v): map(select(.[$k] == $v)) | length;
    ["rules=\(length)", "invariant=\(n("kind"; "invariant"))", "provisional=\(n("kind"; "provisional"))",
     "confidence_high=\(n("confidence"; "high"))", "confidence_med=\(n("confidence"; "med"))", "confidence_low=\(n("confidence"; "low"))",
     "keep=\(n("action"; "keep"))", "rewrite=\(n("action"; "rewrite"))", "drop=\(n("action"; "drop"))",
     "measured=\(map(select(.holds != null)) | length)", "holds=\(n("holds"; true))", "past=\(n("holds"; false))",
     "mechanisms=\(n("form"; "mechanism"))",
     "prose_only=\(map(select(.form == "rule" and .enforced_by == "review")) | length)",
     "limited=\(map(select(.limited)) | length)",
     "scenarios=\(map(select((.scenario // "") != "")) | length)"] | .[]' <<<"$1"
}

# rules_scenarios <states array> -> one line per hard scenario: ok, stale or absent (source not here),
# the source file, the scenario, and the anchor that must stay.
# One line per scenario, with its full source (three files here are called CLAUDE.md); 1 when any is stale.
rules_scenarios() {
  local out
  out=$(jq -r '.[] | select((.scenario // "") != "")
    | "\(if .anchored == true then "ok" elif .anchored == false then "stale" else "absent" end)\t\(.source)\t\(.scenario)\t\(.anchor)"' <<<"$1")
  [ -z "$out" ] || printf '%s\n' "$out"
  ! grep -q '^stale' <<<"$out"
}

# rules_changed <since> -> one tab-separated line per rule line a PR merged since <since> added or
# removed: repo, PR number, PR title, file, + or -, the line. A rule written from one session's own
# review of its own answer landed with no review and reached no human for two weeks ("never explain
# how a piece of the system works unless asked", 2026-11-06), so the briefing lists each one the
# next morning. The config repos are BENCH_CANARY_CONFIG_REPOS. Which PRs merged is the PR store's,
# under the forge each repo lands on (so_checkout_store_key: the private repo lands on Forgejo, and its
# GitHub mirror has no PRs); their files and diffs are that forge's, never a local log: the private
# clone is shallow, and its oldest commit looks like it adds every file.
rules_changed() {
  local since iso dirs dir key name prs rows n title diff
  since="$1"; [[ "$since" =~ ^[0-9]+$ ]] && since="@$since"
  iso=$(date -u -d "$since" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null) || { say "rules --changed: not a time: $1"; return 2; }
  declare -F so_checkout_store_key >/dev/null || . "$BENCH_SO_LIB" || { say "rules --changed: $BENCH_SO_LIB unreadable"; return 1; }
  IFS=: read -ra dirs <<<"$BENCH_CANARY_CONFIG_REPOS"
  for dir in "${dirs[@]}"; do
    key=$(so_checkout_store_key "$dir") || { say "rules --changed: $dir lands on no repo the PR store keys"; return 1; }
    name="${key##*/}"; name="${name#.}"
    # Refreshed first, as fleet-bench review does: a merge since the last pass (a human's on the forge) is
    # in the window, and a store a boot catch-up finds stale answers. A failed refresh leaves pr_store to decide.
    "$SCHEDULES_SYNC" sync-prs --wait "$key" >&2 || true
    prs=$(pr_store "$key" --state merged --since "$iso") || { say "rules --changed: the PR store cannot answer for $key (rc $?)"; return 1; }
    rows=$(jq -r --arg iso "$iso" 'sort_by(.merged_at) | .[] | select((.merged_at // "") >= $iso)
      | [.number, (.title | gsub("\t"; " "))] | @tsv' <<<"$prs") ||
      { say "rules --changed: the PR store's answer for $key is not a PR list"; return 1; }
    rows=$(rc_rule_prs "$key" "$rows") || return 1
    # Authed in this shell, so each diff read below (a subshell) carries the one token.
    [ -z "$rows" ] || [[ "$key" != */*/* ]] || forgejo_ready "$key" || return 1
    while IFS=$'\t' read -r n title; do
      [ -n "$n" ] || continue
      diff=$(rc_diff "$key" "$n") || { say "rules --changed: the diff of $key#$n could not be read"; return 1; }
      # The patterns go through ENVIRON: awk -v would read their backslashes as escapes. A file is
      # named by its new path (the last " b/"), so a rename into a rule file is read.
      RC_PRE="$name"$'\t'"$n"$'\t'"$title" awk '
        BEGIN { ere = ENVIRON["RULES_CHANGED_ERE"]; skip = ENVIRON["RULES_CHANGED_SKIP_ERE"]
                noise = ENVIRON["RULES_CHANGED_NOISE_ERE"]; pre = ENVIRON["RC_PRE"] }
        /^diff --git / { f = $0; sub(/^.* b\//, "", f)
                         keep = (f ~ ere) && !(f ~ skip); hunk = 0; next }
        /^@@/ { hunk = 1; next }
        keep && hunk && /^[-+]/ { t = substr($0, 2); gsub(/^[ \t]+|[ \t]+$/, "", t)
                                  if (length(t) >= 3 && t !~ noise) print pre "\t" f "\t" substr($0, 1, 1) "\t" t }' <<<"$diff"
    done <<<"$rows"
  done
}

# rc_rule_prs <store key> <rows> -> the rows ("number \t title") whose PR changed a rule file
# (RULES_CHANGED_ERE and not RULES_CHANGED_SKIP_ERE), or 100 files or more, since GitHub lists only a PR's
# first 100 and so its diff is read whole. On GitHub one GraphQL read per RULES_CHANGED_BATCH PRs, as a
# day can merge 300; a Forgejo repo keeps every row, and its diffs (read on the LAN) decide.
rc_rule_prs() {
  [ -n "$2" ] || return 0
  [[ "$1" != */*/* ]] || { printf '%s\n' "$2"; return 0; }
  local nums=() q n out keep='' i
  mapfile -t nums < <(cut -f1 <<<"$2")
  for ((i = 0; i < ${#nums[@]}; i += RULES_CHANGED_BATCH)); do
    q=''
    for n in "${nums[@]:i:RULES_CHANGED_BATCH}"; do q+=" p$n: pullRequest(number: $n) { number files(first: 100) { totalCount nodes { path } } }"; done
    out=$(timeout "$RULES_CHANGED_GH_TIMEOUT" gh api graphql -f owner="${1%%/*}" -f name="${1#*/}" \
      -f query="query(\$owner: String!, \$name: String!) { repository(owner: \$owner, name: \$name) {$q } }") ||
      { say "rules --changed: reading the files of $1's merged PRs failed"; return 1; }
    # A PR GitHub answers null (a partial error) fails the read: it would drop out of the list unseen.
    keep+=$(jq -r --arg ere "$RULES_CHANGED_ERE" --arg skip "$RULES_CHANGED_SKIP_ERE" '.data.repository
      | if . == null or any(.[]; . == null) then error("a PR is missing") else . end | .[]
      | select(.files.totalCount >= 100 or any(.files.nodes[]?.path; test($ere) and (test($skip) | not))) | .number' <<<"$out") ||
      { say "rules --changed: the files of $1's merged PRs are not JSON, or GitHub left one out"; return 1; }
    keep+=$'\n'
  done
  awk -F'\t' 'NR == FNR { k[$1]; next } $1 in k' <(printf '%s\n' "$keep") <(printf '%s\n' "$2")
}

# rc_diff <store key> <number> -> the PR's diff from its forge: Forgejo's API (rules_changed authed it), else gh.
rc_diff() {
  if [[ "$1" == */*/* ]]; then so_forgejo_get "$1" "pulls/$2.diff"
  else timeout "$RULES_CHANGED_GH_TIMEOUT" gh pr diff "$2" -R "$1"
  fi
}

# rules_gates [<base>] -> one line per problem the code has against the register, 1 when any: a marker
# naming a row that does not exist, a hook that denies or blocks and names no row, and, against the merge
# base with <base> (default origin/main; no base, no diff check), an added refusal in a gate tool with no
# marker within GATE_NEAR lines above it. A gate cannot merge without a row, and a row says who asked.
rules_gates() {
  local base="${1:-origin/main}" root="$GATE_ROOT" ids f n id mb out="" line files=() legacy=()
  ids=$(jq -r 'select(.id != null) | .id' "$RULES_REGISTER" 2>/dev/null)
  for f in $GATE_TOOLS; do [ -f "$root/$f" ] && files+=("$f"); done
  # a split tool's old single file, .local/bin/<tool>, is where its libs' refusals came from
  for f in "${files[@]}"; do [[ $f =~ ^\.local/src/([^/]+)/ ]] && legacy+=(".local/bin/${BASH_REMATCH[1]}"); done
  while IFS= read -r f; do files+=("$f"); done < <(cd "$root" 2>/dev/null && find "$GATE_HOOKS_DIR" -type f \( -name '*.py' -o -name '*.sh' \) 2>/dev/null | sort)
  [ "${#files[@]}" -gt 0 ] || { say "rules --gates: no gate code under $root"; return 1; }
  for f in "${files[@]}"; do
    while IFS=: read -r n line; do
      id=$(sed -nE "s/${GATE_MARKER_ERE}/\\1/p" <<<"$line" | awk 'NR==1')
      [ "$n" -le 1 ] || ! sed -n "$((n - 1))p" "$root/$f" | grep -qE '\\$' ||
        out+="misplaced gate: $f:$n: the marker sits inside a continued command, which it would swallow; put it above the command"$'\n'
      [ "$id" = none ] || grep -qxF -- "$id" <<<"$ids" || out+="unregistered gate: $f:$n: gate: $id has no row in the register"$'\n'
    done < <(grep -nE "$GATE_MARKER_ERE" "$root/$f")
    case "$f" in "$GATE_HOOKS_DIR"/*)
      if grep -qE "$GATE_DENY_ERE" "$root/$f" && ! grep -qE "$GATE_MARKER_ERE" "$root/$f"; then
        out+="unmarked gate: $f: it denies or blocks and names no register row (# gate: <id>)"$'\n'
      fi ;;
    esac
  done
  if mb=$(git -C "$root" merge-base HEAD "$base" 2>/dev/null); then
    local d dfile=""
    while IFS=$'\t' read -r dfile n line; do
      [ -n "$dfile" ] || continue
      sed -n "$(( n > GATE_NEAR ? n - GATE_NEAR : 1 )),${n}p" "$root/$dfile" | grep -qE "$GATE_MARKER_ERE" ||
        out+="unmarked refusal: $dfile:$n: an added refusal names no register row; add # gate: <id> (or # gate: none for a usage error) above it: ${line:0:90}"$'\n'
    done < <(git -C "$root" diff --no-color --no-ext-diff --src-prefix=a/ --dst-prefix=b/ -U0 "$mb" -- "${files[@]}" "${legacy[@]}" | awk -v re="$GATE_REFUSE_ERE" -f "$BENCH_BIN/../src/fleet-bench/gate-refusals.awk")
  fi
  [ -z "$out" ] || { printf '%s' "$out"; return 1; }
}

cmd_rules() {
  local states problems
  [ "${1:-}" != --changed ] || { rules_changed "${2:?rules --changed needs a since time}"; return; }
  [ "${1:-}" != --new ] || { shift; rules_new "$@"; return; }
  [ "${1:-}" != --gates ] || { rules_gates "${2:-}"; return; }
  states=$(rules_states | jq -s .) || { say "rules: the register's sources could not be read"; return 2; }
  problems=$(rules_problems "$states"; rules_prose_problems "$states"; rules_lesson_problems)
  case "${1:-}" in
    --json) echo "$states" ;;
    --check) [ -z "$problems" ] || { echo "$problems"; return 1; } ;;
    --scenarios) rules_scenarios "$states" ;;
    "") rules_summary "$states"; [ -z "$problems" ] || echo "$problems" ;;
    *) say "rules: unknown option $1"; return 2 ;;
  esac
}
