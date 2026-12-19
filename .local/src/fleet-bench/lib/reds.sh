# shellcheck shell=bash
# fleet-bench lib/reds.sh: What is red now, read only: watch, alert, failed-unit, log and red-item rows, the cleanup holds, reds_json and the reds subcommand; fleet-triage sources it for its rows.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# reds_watch <op> ... -> that watch-reds op (fleet-bench store, src/bench/triage.rs WatchReds), given
# what it reads beside the routes settings: the quarantine store (watch_quarantine_dir), the off
# projects (dispatch_off_list; none passed when they cannot be read, and a watch with a project then
# says so and files as on), the priority words a watch level ranks on (priority.sh PRIO_WORDS: capped at
# high, low's rank for a level that is no word), the patience at TRIP (TRIAGE_WATCH_AFTER,
# TRIAGE_WATCH_HIGH_AFTER at high and urgent) and the alerts the aggregate watch lists (triage_alerts).
# A paused (`<name>.yaml.paused`), off or stale watch is no live red: Sentinel stopped polling a stale
# one (razer-laptop's frozen 11-19 home-k3s-kubeconfig-cert trip filed #high hc-1376 on 11-30 while the
# lease holder read OK), and the human turned an off one's project off (ar-7109).
reds_watch() {
  local op=$1 q list off=(); shift
  q=$(watch_quarantine_dir) || q=
  ! list=$(dispatch_off_list) || off=(--off "$list")
  routes_store "$op" --quarantine "$q" "${off[@]}" --prio "${PRIO_WORDS[*]}" --after "$TRIAGE_WATCH_AFTER" \
    --high-after "$TRIAGE_WATCH_HIGH_AFTER" --alerts <(triage_alerts) "$@"
}

# watch_paused <name> -> 0 when the watch is paused (`<name>.yaml.paused`). Its state is kept for when
# it resumes, but it is no live red: `watch-companion-loop list` shows it PAUSED, and triage neither
# files nor keeps a row for it.
watch_paused() { bench_store watch-paused "$1" --watches "$TRIAGE_WATCHES"; }

# failed_units -> "<unit> TAB <Result> TAB <LoadState> TAB <Transient>" for each failed user unit.
# Status 1 when systemctl cannot list them, so a reader can tell "none failed" from "could not read".
failed_units() {
  local list u
  list=$($TRIAGE_SYSTEMCTL --user list-units --failed --plain --no-legend 2>/dev/null) || return 1
  awk '{ print $1 }' <<<"$list" | while read -r u; do
    [ -n "$u" ] || continue
    printf '%s\t%s\t%s\t%s\n' "$u" "$($TRIAGE_SYSTEMCTL --user show -p Result --value "$u" 2>/dev/null)" \
      "$($TRIAGE_SYSTEMCTL --user show -p LoadState --value "$u" 2>/dev/null)" \
      "$($TRIAGE_SYSTEMCTL --user show -p Transient --value "$u" 2>/dev/null)"
  done
}

# triage_rows -> key, text and priority (tab-separated) for each runtime fault that persists: a
# scheduled runner whose last-outcome is FAILED or STALLED (triage_runner_rows), a failed user unit, and a Sentinel
# watch held at TRIP past TRIAGE_WATCH_AFTER, or TRIAGE_WATCH_HIGH_AFTER when high or urgent.
# FAILED, a failed unit and a high or urgent watch are #high. Sentinel stays observe-only: this
# reads its state files. The watch rows are the binary's (triage-watch-rows): a quarantine
# (`watch-companion-loop quarantine`) files no row until its UNTIL unless the probe names a red it was
# not taken on (ar-3916), and the aggregate Alertmanager watch files one row a firing alert.
triage_rows() {
  local t
  t=$(now)
  triage_runner_rows
  # less a unit triage_reset_gone cleared (or, on a dry run, would): it is no fault
  failed_units | bench_store triage-unit-rows --gone <(printf '%s\n' "${TRIAGE_GONE:-}")
  reds_watch triage-watch-rows --now "$t"
}

# log_lines -> each readable run of the last TRIAGE_LOG_HOURS, oldest first, as "<name> TAB <err
# start>", then one "<name> TAB <err start> TAB <normalized> TAB <line>" per error line it logged.
# Each run's bytes come from its runs.jsonl err range; a range past the end of the log was rotated
# away and is no run. An error line is one TRIAGE_ERR_RE matches and TRIAGE_INFO_RE does not, case
# folded, and its normalized form is log_norm's (the binary's triage-log-lines). rc 1 when
# runs.jsonl cannot be read. In a triage pass (TRIAGE_LOG_READ set) it answers from the one read
# triage_snap kept, which triage_log_rows and log_recent then share.
log_lines() {
  local sd
  if [ -n "${TRIAGE_LOG_READ:-}" ]; then
    [ "$TRIAGE_LOG_READ" = 1 ] || return 1
    [ -z "$TRIAGE_LOG_LINES" ] || printf '%s\n' "$TRIAGE_LOG_LINES"
    return 0
  fi
  proof_lib && sd=$(proof_state_dir)
  [ -n "$sd" ] && [ -r "$sd/runs.jsonl" ] || return 1
  bench_store triage-log-lines --state-dir "$sd" --since $(($(now) - TRIAGE_LOG_HOURS * 3600)) --err-re "$TRIAGE_ERR_RE" --info-re "$TRIAGE_INFO_RE"
}

# triage_log_rows -> one row per runner stderr error signature seen in BENCH_GUARD_RECUR or more
# runs of the last TRIAGE_LOG_HOURS, one of them among the runner's newest BENCH_GUARD_RECUR readable
# runs: a cause fixed earlier in the window is not red now, and cause_tries would count its merged
# fix as one that did not hold. That many runs outlast a dispatch pass for the fastest runner, so an
# intermittent error is still seen. #high at twice the recurrence. The math and each row's 8-hex
# signature are the binary's (triage-log-rows). A signature whose line names its runner's recorded
# failure why (the runner's activity.log) is that runner's fault: its row carries the runner row's
# key as a 4th column, and triage_route gives it the runner's cause, so the two are one board row.
triage_log_rows() {
  local sd=
  proof_lib && sd=$(proof_state_dir)
  log_lines | bench_store triage-log-rows --recur "$BENCH_GUARD_RECUR" ${sd:+--state-dir "$sd"}
}

# bench_red_items <epoch> -> the cc:red_now items red now and TRIAGE_WATCH_AFTER ago, the same patience a
# watch gets, because the rule has no "since" to read.
bench_red_items() {
  local out
  out=$(prom_q "cc:red_now and (cc:red_now offset ${TRIAGE_WATCH_AFTER}s)" "$1" 2>/dev/null) || return 1
  jq -r '.data.result[]?.metric.item // empty' <<<"$out"
}

# triage_red_rows -> a row for each cc:red_now item with no state on this machine: reds another host
# watches, such as the voice pucks. A watch or runner with local state already has its own row
# (the binary's triage-red-rows reads both). Each title carries the day TRIAGE_RED_SINCE_FILE says the
# item went red (red_since), so a dropped red holds only that red (ar-9641). Only `triage_red_rows keep`,
# a triage pass that files, rewrites that file, and not when TRIAGE_RED_CMD failed: a read that failed
# lists no reds, and keeping it would mark each one gone. A dry run and reds_live only read the file.
# In a triage pass (TRIAGE_RED_READ set) it answers from the one read triage_snap kept, which
# triage_retire also reads: a check(red) row closes only on a read that says its item is not red.
triage_red_rows() {
  local t items keep=(); t=$(now)
  [ "${1:-}" = keep ] && keep=(--keep)
  if [ -n "${TRIAGE_RED_READ:-}" ]; then
    items=$TRIAGE_RED_ITEMS
    [ "$TRIAGE_RED_READ" = 1 ] || keep=()
  else
    items=$($TRIAGE_RED_CMD "$t") || keep=()
  fi
  printf '%s\n' "$items" | bench_store triage-red-rows --watch-state "$TRIAGE_WATCH_STATE" --conf-dir "$LEDGER_CONF_DIR" \
    --since-file "$TRIAGE_RED_SINCE_FILE" --now "$t" --gap "$TRIAGE_RED_GAP" "${keep[@]}"
}

# reds_spent -> the count of TRIAGE_SPENT_FILE, ? when no triage pass wrote it in TRIAGE_SPENT_STALE_MIN
reds_spent() { bench_store reds-spent --file "$TRIAGE_SPENT_FILE" --stale-min "$TRIAGE_SPENT_STALE_MIN"; }

# hold_ledger <owner/repo> -> "<ledger name> <base branch>" from `schedules-sync repos`, the one
# list of watched repos: a GitHub repo as listed, else a Forgejo one as forgejo:owner/repo (the
# name pr_ci uses), else "prs-only" for a repo listed only for its PRs (a work or client repo whose
# runs the ledger never reads), else the repo and main, which the ledger then answers for.
hold_ledger() {
  { "$SCHEDULES_SYNC" repos 2>/dev/null || echo '[]'; } | jq -r --arg want "${1,,}" --arg fallback "$1 main" '
    def on($f): map(select(.forge == $f and (.repo | ascii_downcase) == $want)) | first | select(.);
    (on("github") | "\(.repo) \(.base)") // (on("forgejo") | "forgejo:\(.repo | ascii_downcase) \(.base)")
      // (on("prs-only") | "prs-only \(.base)") // $fallback'
}

# moved_map <slugs, one a line> -> {lowercase old slug: the slug GitHub answers}, the one old -> new map of
# fleet-bench: each owner/repo the run ledger does not list that moved (repo_moved, origin-repo.sh) to
# one it lists. A record keeps its repo's slug at the time, and a moved repo's old slug is in no list:
# Kblack0610/.dotfiles became kblack0610-lab/.dotfiles on 2026-12-08, then BlackNBrownStudios/.dotfiles.
# A repo that did not move, a failed read, an unreadable list, a Forgejo host/owner/repo, or a move to
# a slug the ledger does not list is left out, so its slug stands.
moved_map() {
  local listed repo to moved='{}'
  listed=$("$SCHEDULES_SYNC" repos 2>/dev/null </dev/null | jq -c 'map(.repo | ascii_downcase)' 2>/dev/null) || listed=''
  [ -n "$listed" ] || { echo '{}'; return 0; }
  while IFS= read -r repo; do
    to=$(repo_moved "$repo" "$listed" </dev/null) || continue
    jq -e --arg r "${to,,}" 'index($r)' <<<"$listed" >/dev/null || continue
    moved=$(jq -c --arg f "$repo" --arg t "$to" '. + {($f): $t}' <<<"$moved")
  # bounded: listed is the ledger's repo list (tens of slugs), moved one pair per moved repo
  done < <(jq -Rrn --argjson l "$listed" '[inputs | ascii_downcase | select(test("^[^/]+/[^/]+$"))] | unique[] | select(IN($l[]) | not)')
  printf '%s\n' "$moved"
}

# hold_moved <merges, one a line> -> the merges, one a line, each repo renamed by moved_map: a merge of a
# moved repo from before its move read "not in the run ledger" and was held against nothing. A slug
# moved_map leaves out stays, which hold_reds then names.
hold_moved() {
  local moved
  moved=$(jq -r '.repo' <<<"$1" | moved_map)
  # bounded: one old -> new slug pair per moved repo
  jq -c --argjson m "$moved" '.repo = ($m[.repo | ascii_downcase] // .repo)' <<<"$1"
}

# hold_runs <owner/repo> -> the runs main's pushes started, from main_runs (exit 3: the run ledger
# does not sync the repo; exit 5: it lists the repo for its PRs alone, so no run of it is ever read).
# A scheduled run is left out: it fails on the environment moving, not on a merge.
hold_runs() {
  local runs name base
  read -r name base < <(hold_ledger "$1")
  [ "$name" != prs-only ] || return 5
  runs=$(main_runs "$name" "$base" 2>/dev/null) || return   # its caller names the read it could not make
  jq -c 'map(select(.event == "push"))' <<<"$runs"
}

# hold_memo <key> <command...> -> the command's output, kept for a read that cannot change (a run's
# log, a commit's files, a file at a sha): a red stands for many passes and every hub refresh and KPI
# sample reads it, on the REST budget of 2026-10-29. A failed read is not kept.
hold_memo() {
  local file="$MAIN_CACHE/hold_$1" out tmp
  shift
  [ -e "$file" ] && { cat "$file"; return; }
  out=$("$@") || return 1
  mkdir -p "$MAIN_CACHE"
  find "$MAIN_CACHE" -maxdepth 1 -name 'hold_*' -mtime +"$REDS_DAYS" -delete
  # mktemp, not $$: concurrent sections (par_go) share the parent's $$
  tmp=$(mktemp "$file.XXXXXX") && printf '%s\n' "$out" > "$tmp" && mv "$tmp" "$file"
  printf '%s\n' "$out"
}

# hold_failed <owner/repo> <run id> -> the bats files that failed in that run, repo-relative; rc 1
# when its log cannot be read, or is not there yet. gh cannot read a Forgejo run's log, so one names
# no file and counts against the merges since the last green, like any red that names none. Only a
# TAP diagnostic line (# first, then perhaps "(from function `setup'") names a failure: a bats
# warning (BW02) prints the same "in test file" trace without the #, and named a file that passed
# (ar-4122).
hold_failed() {
  local log
  [[ $(hold_ledger "$1") != forgejo:* ]] || return 0
  log=$(gh run view "$2" -R "$1" --log-failed 2>/dev/null) && [ -n "$log" ] || return 1
  { grep -oE '#[^,]*in test file [^,]+\.bats' <<<"$log" || true; } | sed -E 's#.*[ /](unit|integ|ui)/#tests/\1/#' | sort -u
}

# hold_test <owner/repo> <sha> <file> -> the file's text at that sha
hold_test() {
  gh api -H 'Accept: application/vnd.github.raw+json' "repos/$1/contents/$3?ref=$2" 2>/dev/null
}

# hold_streak <owner/repo> <streak> <runs> <merges> -> the record for main's red streak, if it counts
# against a merge: one landed at or before the first red and within HOLD_HOURS of it. A merge's time
# is its own run's, since the item finishes after the push. The failed bats files narrow that to the
# merges whose area they are, the ones the Stop hook would pick for what each changed; a red that names none (lint, rust, a timeout) leaves only the merges
# in last green..first red. The window, the hits since green and the record are the binary's
# (hold-streak-near, -hits, -record); the runs reach it by file, since main's push runs pass the
# 128 KB one-argument limit (ar-1619).
hold_streak() {
  local repo=$1 streak=$2 near id failed sha msha m f paths hits unread=0
  local -A body
  near=$(bench_store hold-streak-near --repo "$repo" --streak <(printf '%s\n' "$streak") --runs <(printf '%s\n' "$3") \
    --hold-s "$((HOLD_HOURS * 3600))" <<<"$4") || return 1
  [ -n "$near" ] || return 0
  id=$(jq -r .red.id <<<"$streak")
  failed=$(hold_memo "failed_${repo//\//_}_$id" hold_failed "$repo" "$id") ||
    { say "hold: cannot read the log of run $id on $repo"; return 1; }
  sha=$(jq -r .red.headSha <<<"$streak")
  if [ -n "$failed" ]; then
    while IFS= read -r f; do
      body[$f]=$(hold_memo "test_${repo//\//_}_${sha}_${f//\//_}" hold_test "$repo" "$sha" "$f") ||
        { say "hold: cannot read $f on $repo at ${sha:0:8}"; unread=1; }
    done <<<"$failed"
    hits=$(rc=0; while IFS= read -r m; do
      msha=$(jq -r .sha <<<"$m")
      paths=$(hold_memo "files_${repo//\//_}_$msha" commit_paths "$repo" "$msha" 2>/dev/null) ||
        { say "hold: cannot read the files of $repo ${msha:0:8}"; rc=1; continue; }
      for f in "${!body[@]}"; do
        test_picked "$paths" "$f" <<<"${body[$f]}" && { printf '%s\n' "$m"; break; }
      done
    done <<<"$near"; exit "$rc") || unread=1
  else
    hits=$(bench_store hold-streak-hits --streak <(printf '%s\n' "$streak") <<<"$near") || return 1
  fi
  [ -n "$hits" ] || return "$unread"
  bench_store hold-streak-record --streak <(printf '%s\n' "$streak") --failed "$failed" <<<"$hits" || return 1
  return "$unread"
}

# repo_path <file> -> "owner/repo<TAB>path" for the checkout holding the file, links followed, so a
# stowed script lands in the repo it was written in, and a link a merge left dangling still names
# the path it removed; rc 1 when it is in no checkout with an origin
repo_path() {
  local f top url
  f=$(readlink -f "$1") && [ -d "${f%/*}" ] || return 1
  top=$(git -C "${f%/*}" rev-parse --show-toplevel 2>/dev/null) || return 1
  url=$(origin_repo "$top") || return 1
  printf '%s\t%s\n' "${url,,}" "${f#"$top"/}"
}

# liveness_reach -> repo_path of each file a runner the fleet-liveness probe names runs from: its
# conf and each $HOME-, ~- or /-rooted word of its COMMAND; rc 1 when the probe's output cannot be
# read. The probe prints one "<runner>: <fault>" line each; a line naming no runner conf (a fleet
# pause) reaches nothing.
liveness_reach() {
  local n c cmd w words o="$TRIAGE_WATCH_STATE/fleet-liveness.out"
  [ -r "$o" ] || return 1
  { grep -oE '^[A-Za-z0-9_.-]+:' "$o" || true; } | tr -d : | sort -u |
  while IFS= read -r n; do
    for c in "$LEDGER_CONF_DIR"/*.conf; do
      [ -e "$c" ] || continue
      [ "$(sed -n '/^NAME=/{s///p;q;}' "$c" | tr -d "\"'")" = "$n" ] || [ "$(basename "$c" .conf)" = "$n" ] || continue
      repo_path "$c" || true
      cmd=$(sed -n '/^COMMAND=/{s///p;q;}' "$c" | tr -d "\"'")
      read -ra words <<<"$cmd"
      for w in "${words[@]}"; do
        w=${w//'${HOME}'/$HOME}; w=${w//'$HOME'/$HOME}; [[ "$w" == '~/'* ]] && w=$HOME/${w#'~/'}
        [[ "$w" == /* ]] && { repo_path "$w" || true; }
      done
      break
    done
  done
}

# hold_reaching <merges, one a line> <reach> -> each merge, a line, that changed a file of the
# reach in its repo; rc 1 when a merge's files cannot be read
hold_reaching() {
  local m repo msha paths rc=0
  [ -n "$2" ] || return 0
  while IFS= read -r m; do
    repo=$(jq -r .repo <<<"$m"); msha=$(jq -r .sha <<<"$m")
    awk -F'\t' -v r="${repo,,}" '$1 == r { f = 1 } END { exit !f }' <<<"$2" || continue
    paths=$(hold_memo "files_${repo//\//_}_$msha" commit_paths "$repo" "$msha" 2>/dev/null) ||
      { say "hold: cannot read the files of $repo ${msha:0:8}"; rc=1; continue; }
    awk -F'\t' -v r="${repo,,}" 'NR == FNR { if ($1 == r) want[$2]; next } $0 in want { f = 1; exit } END { exit !f }' \
      <(printf '%s\n' "$2") <(printf '%s\n' "$paths") && printf '%s\n' "$m"
  done <<<"$1"
  return "$rc"
}

# hold_reds <now> <queue items> -> one record a line for each red now that counts against a cleanup
# merge: {name, what, merges}. fleet-liveness counts once it is past triage's patience, so a flap
# stays out, and only against a merge liveness_reach says could reach a runner its probe names.
# A repo or run that cannot be read, or that the run ledger does not hold, says so and
# counts as nothing, and the return is 1 so a caller that needs "not red" can tell that from "unknown".
# A repo the ledger lists for its PRs alone (prs-only) has no main to guard: it is skipped quietly.
# The merges, one a line, the trip's window and the record are the binary's (hold-merges,
# hold-trip-near, hold-trip-record).
hold_reds() {
  local t=$1 merges repo runs rc streak since near hits='' reach w=fleet-liveness h=$((HOLD_HOURS * 3600)) unread=0
  # pr: and merged: are lists in step, one PR per repo (agent-land)
  merges=$(bench_store hold-merges <<<"$2") || return 1
  [ -n "$merges" ] || return 0
  merges=$(hold_moved "$merges") || return 1
  if since=$(reds_watch triage-watch-tripped "$w" --now "$t"); then
    near=$(bench_store hold-trip-near --since "$since" --hold-s "$h" <<<"$merges") || { near=''; unread=1; }
    if [ -n "$near" ]; then
      reach=$(liveness_reach) || { say "hold: cannot read the fleet-liveness probe output"; unread=1; }
      hits=$(hold_reaching "$near" "$reach") || unread=1
    fi
    [ -z "$hits" ] || bench_store hold-trip-record --since "$since" --watch "$w" <<<"$hits" || unread=1
  fi
  while IFS= read -r repo; do
    rc=0; runs=$(hold_runs "$repo") || rc=$?
    # A prs-only repo has no runs to read by its config: nothing to hold, and not an unknown.
    [ "$rc" -ne 5 ] || continue
    if [ "$rc" -eq 3 ]; then say "hold: $repo is not in the run ledger (schedules-sync repos), so nothing guards its main"; unread=1; continue; fi
    [ "$rc" -eq 0 ] || { say "hold: cannot read the runs on $repo main"; unread=1; continue; }
    while IFS= read -r streak; do
      hold_streak "$repo" "$streak" "$runs" "$merges" || unread=1
    done < <(bench_store hold-streaks --stale-hours "$MAIN_STALE_HOURS" <<<"$runs")
  done < <(jq -r .repo <<<"$merges" | LC_ALL=C sort -u)
  return "$unread"
}

# reds_queue_lines <now> -> the queue lines of the last REDS_DAYS, one item a line
reds_queue_lines() {
  bench_read $TRIAGE_ITEMS_CMD --since "$(date -d "@$(($1 - REDS_DAYS * 86400))" +%F)" 2>/dev/null
}

# reds_items <now> -> the queue items of the last REDS_DAYS as one array; rc 1 when unreadable.
# fleet-triage reads row holds from every item, so this one keeps them all.
reds_items() { reds_queue_lines "$1" | bench_store reds-items; }

# red_cleanup_items <now> -> the red and cleanup items of the last REDS_DAYS as one array, the only
# ones reds_json and its readers look at; rc 1 when unreadable. The rest are kept out as the lines
# stream: 4k items (9 MB) were slurped and parsed again by five jq passes on every read, 195 of
# them red, and agent-web re-runs this on each queue write (agent-web-bug-bash-1207).
red_cleanup_items() {
  reds_queue_lines "$1" | jq -cn "$JQ_LIB"'[inputs | select(tagged("red") or tagged("cleanup"))]'
}

# reds_live <hold_reds records> -> the row key of each thing red right now, one a line: every triage
# row, every hold, plus every watch at TRIP whatever its age, so a fix that came back counts before
# triage would file it.
reds_live() {
  { triage_rows; triage_log_rows; triage_red_rows; } | cut -f1
  jq -r "$JQ_LIB"'hold_key' <<<"$1"
  watch_keys TRIP
}

# watch_since <watch> -> the epoch Sentinel's <watch>.since holds; nothing when it is missing or not a
# number, and status 1 when it cannot be read
watch_since() { bench_store triage-watch-since --watch-state "$TRIAGE_WATCH_STATE" --watch "$1"; }

# watch_keys <state> -> the row key of every watch in that Sentinel state, one a line (watch_title, its
# trip day from `.since`, else 1970-01-01), less a paused or off one; at TRIP less the aggregate alert
# watch while it lists alerts, as its alerts are its rows
watch_keys() { reds_watch triage-watch-keys "$1"; }

# red_titles <titles> -> `notes row parse`'s line for each title (reds-titles' lines, in order),
# which reds-json joins to its title (the grammar's home is notes-cli); nothing for no title. Fails,
# saying so, when the verb fails; reds-json fails when it answers short.
red_titles() {
  [ -n "$1" ] || return 0
  notes row parse <<<"$1" || { say "reds: notes row parse failed (an old notes? notes-bootstrap --build-only)"; return 1; }
}

# routed_titles <titles> -> "<route> TAB <title>" for each title a TRIAGE_ROUTES line matches
# (fleet-bench's triage-routed). reds-json reads alert as "alert route" (its owner item files the human's part as one
# ask and fixes what is not theirs) and owned:<row> as "owned" (that row is the red's owner, as
# triage reads both, triage.sh cause_tries), so no merge alone clears it.
# A closed owner row is routes_unresolved's to flag, as triage still reads the route as owned.
routed_titles() {
  [ -n "$1" ] || return 0
  bench_store triage-routed --routes "$TRIAGE_ROUTES" <<<"$1"
}

# quarantined_watches <now> -> "<taken epoch> TAB <watch>" for each watch a live quarantine holds at
# <now> (watch_quarantined: open, and covering every red line): its red waits on the owner the
# quarantine names. The taken epoch is when its covers were last taken (<watch>.quarantine.taken, which
# watch-companion-loop writes with them), else its AT field, the first start a renewal keeps for the cap: a
# fix that merged before the owner retook the covers on the red after it is the owner's, one that merged
# after still counts (ar-9156). "Merged" is the PR's merge time (merged_prs), the item's finish only for a PR
# the ledger lacks (ar-10644). reds-json keeps only an all-digit one.
quarantined_watches() {
  local f n at t
  for f in "$(watch_quarantine_dir)"/*.quarantine; do
    [ -e "$f" ] || continue
    n=${f##*/} n=${n%.quarantine}
    watch_quarantined "$TRIAGE_WATCH_STATE" "$n" "$1" || continue
    read -r _ _ at _ < "$f"
    t=; [ -r "$f.taken" ] && read -r t _ < "$f.taken"
    [[ "$t" =~ ^[0-9]+$ ]] && at=$t
    printf '%s\t%s\n' "$at" "$n"
  done
  return 0
}

# merged_prs -> "<merge epoch> TAB <owner/repo#N>" for each PR the ledger ($CI, pr-ci.jsonl) holds a merge
# time for: a fix's merge time, which an item's own finish lags (a shepherd close, a wind-down), so a
# quarantine taken between the two reads as after the merge (ar-10644). Nothing when it is unreadable:
# reds-json then falls back to each item's finish.
merged_prs() {
  [ -r "${CI:-}" ] || return 0
  jq -r 'select((.merged_epoch | type) == "number" and .repo and .number) | "\(.merged_epoch | floor)\t\(.repo)#\(.number)"' "$CI" 2>/dev/null || true
}

# reds_rowed < board_key_rows -> "id TAB key" for each open or started row fleet-bench filed with a cause.
reds_rowed() {
  local raw cause origin key id='<!-- id:([a-z]+-[0-9]+)'
  while IFS=$'\t' read -r _ _ _ raw cause origin; do
    [[ $raw =~ ^-\ \[[\ /]\] ]] && [ "$origin" = fleet-bench ] && key=$(cause_key "$cause") && [[ $raw =~ $id ]] || continue
    printf '%s\t%s\n' "${BASH_REMATCH[1]}" "$key"
  done
}

# reds_json <now> -> one JSON object a line per red queue item queued in the last REDS_DAYS, then
# per merged cleanup item (cleanup: true, its outcome the hold: the reds line of the usage above): what
# was red, its cause, when it was queued and finished, its PR and merge, and its outcome. A merged
# fix is "fixed" only while nothing it was queued for is red now and no later item was queued for the same red
# (came_back in src/bench/reds.rs; the loop that left fleet-bottleneck 9 "fixed" merges in 7 days, 2026-12-07); either is "came back", red the whole time is "still red", red now with its row routed
# to alert is "alert route" (its owner item files the ask and fixes the rest, so a merge alone does not clear it), and
# red now with its row routed to owned:<row>, or its watch held by a live quarantine taken after the
# merge, is "owned" (its owner is that row or the quarantine's, so no merge of this item clears it).
# Each red row also names its item's board row id (row, the ticket) and session, and a fix in hand (queued or fixing) its due epoch,
# which the overviews read as past its ETA (hub_core::alerts). A miss (still red or came back) names its
# owner: the later item queued for the same red, else, while its red is live, row:<id> of the open
# KPI_BOARD row keyed on it, which triage re-queues fix items from; reds_unfixed counts only a miss
# with none (ar-9159: all 46 misses ar-9156 found were owned). Counted, never judged.
# Returns 3 after its rows when a cleanup hold (hold_reds said which) or the board could not be read:
# a red that hold should key may be missing from live, so a fix can read fixed while its red is not
# gone, and a miss its board row owns reads unowned.
reds_json() {
  local t="$1" items titles holds live parsed routed quarantined board= rowed partial=0
  items=$(red_cleanup_items "$t") || { say "reds: cannot read the queue ($TRIAGE_ITEMS_CMD)"; return 1; }
  titles=$(bench_store reds-titles <<<"$items") || return 1
  parsed=$(red_titles "$titles") || return 1
  routed=$(routed_titles "$titles")
  quarantined=$(quarantined_watches "$t")
  holds=$(hold_reds "$t" "$items") || partial=3
  live=$(reds_live "$holds" | sort -u)
  # each open or started fleet-bench row's id and key, read off its cause (cause_key) whatever its title says,
  # for owners; a row owns a miss only while its red is live, so with nothing live the board is not read
  [ -z "$live" ] || board=$(bench_read board_key_rows "$KPI_BOARD") || { say "reds: cannot read the $KPI_BOARD board"; partial=3; }
  rowed=$(reds_rowed <<<"$board")
  # the math is the binary's (src/bench/reds.rs), and it reads each watch's last trip from
  # Sentinel's state dir; each input grows with the queue or the watches, past the 128 KB one
  # argument can carry, so they go in as files
  bench_store reds-json --live <(printf '%s\n' "$live") --watch-state "$TRIAGE_WATCH_STATE" \
    --holds <(printf '%s\n' "$holds") --parsed <(printf '%s\n' "$parsed") --routed <(printf '%s\n' "$routed") \
    --quarantined <(printf '%s\n' "$quarantined") --merged <(merged_prs) --rowed <(printf '%s\n' "$rowed") --now "$t" --hold-s "$((HOLD_HOURS * 3600))" \
    --samples "$REDS_ETA_SAMPLES" <<<"$items" || return 1
  return "$partial"
}

# reds_counts <now> -> the KPI lines: merged fixes whose red is back or never went (reds_unfixed),
# and the median minutes from queued to merged (red_fix_min_p50), ? when the queue cannot be read;
# reds_unfixed alone is ? when a cleanup hold or the board cannot be (reds_json returns 3), since it reads what is red now and who owns it
reds_counts() {
  local rows rc=0
  rows=$(reds_json "$1") || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || { echo "reds_unfixed=?"; echo "red_fix_min_p50=?"; return 0; }
  bench_store reds-counts --fix "$FIX_SINCE" --partial "$rc" <<<"$rows"
}

cmd_reds() {
  local json=0 rows rc=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --json) json=1 ;;
      --days) REDS_DAYS="${2:?--days needs a count}"; shift ;;
      *) say "usage: fleet-bench reds [--json] [--days N]"; return 2 ;;
    esac
    shift
  done
  [[ "$REDS_DAYS" =~ ^[1-9][0-9]*$ ]] || { say "reds: --days takes a day count"; return 2; }
  # reds_json said why; a partial read (3) still lists its rows, and the text says what it may miss
  rows=$(reds_json "$(now)") || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || return 1
  # --json keeps exit 0 and its rows for the overviews (a nonzero exit reads as an error there), so it says it on stderr
  if [ "$rc" -eq 3 ]; then
    local u="unreadable: a cleanup hold or the $KPI_BOARD board could not be read, so a fix below may read fixed while its red is live"
    if [ "$json" = 1 ]; then echo "$u" >&2; else echo "$u"; fi
  fi
  if [ "$json" = 1 ]; then [ -z "$rows" ] || printf '%s\n' "$rows"; return 0; fi
  [ -n "$rows" ] || { echo "no red fix queued in the last $REDS_DAYS days"; return 0; }
  # looping: a red queued again after TRIAGE_CAUSE_BACKS or more of its items closed ok (no cancelled, no-fix or
  # unmerged-PR close, which cause_backs does not count either), the loop triage gives one owner
  bench_store reds-table --days "$REDS_DAYS" --backs "$TRIAGE_CAUSE_BACKS" <<<"$rows"
}
