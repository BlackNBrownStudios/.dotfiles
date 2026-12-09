# shellcheck shell=bash
# fleet-bench lib/reds.sh: What is red now, read only: watch, alert, failed-unit, log and red-item rows, the cleanup holds, reds_json and the reds subcommand; fleet-triage sources it for its rows.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# watch_sev <name> -> the level of its trip now, else the severity in its manifest (sentinel-watch.sh
# watch_trip_level): a probe's `page:` level (alertmanager-fleet) outranks the manifest's fallback. It
# sets a row's priority only; the patience below stays the manifest's severity (watch_severity).
# watch_rank <level> <var> sets the caller's <var> to the level's rank, with no fork: a watch level is its own scale on the priority words
# (priorities.json), so it takes the level's rank, capped at high (a red is never urgent on its own),
# and low's for a level that is no word.
# watch_after <severity> -> seconds it must stay at TRIP before it is a red: the short wait at high.
# watch_pri <level> -> the `#<word>` a red row at that watch level files at.
watch_sev() { watch_trip_level "$TRIAGE_WATCHES/$1.yaml" "$TRIAGE_WATCH_STATE"; }

watch_rank() {
  local -n _watch_rank=$2
  local i hit='' high='' low=''
  for i in "${!PRIO_WORDS[@]}"; do
    case ${PRIO_WORDS[i]} in high) high=$i ;; low) low=$i ;; esac
    [ "${PRIO_WORDS[i]}" != "$1" ] || hit=$i
  done
  _watch_rank=${hit:-$low}
  [ "$_watch_rank" -ge "$high" ] || _watch_rank=$high
}

watch_after() {
  local rank
  watch_rank "$1" rank
  if [ "${PRIO_WORDS[rank]}" = high ]; then echo "$TRIAGE_WATCH_HIGH_AFTER"; else echo "$TRIAGE_WATCH_AFTER"; fi
}

watch_pri() { local rank; watch_rank "$1" rank; echo "#${PRIO_WORDS[rank]}"; }

# watch_paused <name> -> 0 when the watch is paused (`<name>.yaml.paused`). Its state is kept for when
# it resumes, but it is no live red: `watch-companion-loop list` shows it PAUSED, and triage neither
# files nor keeps a row for it.
watch_paused() { [ -e "$TRIAGE_WATCHES/$1.yaml.paused" ]; }

# watch_off <name> -> 0 when the watch's `project:` is one the human turned off (dispatch_off_list). Like a
# paused watch it is no live red: triage files no row for it and retires the one it had (ar-7109). An
# unreadable switch is said and reads as on, so the red still files.
watch_off() {
  local p off
  p=$(watch_field "$TRIAGE_WATCHES/$1.yaml" project) && [ -n "$p" ] || return 1
  off=$(dispatch_off_list) || { warn "watch $1: the off projects (#dispatch/off) cannot be read, so it files as on"; return 1; }
  dispatch_off_project "$off" "$p"
}

# watch_tripped_since <name> <now> -> when the watch tripped, once it is past triage's patience; never for a paused
# or an off watch (watch_off). A stale TRIP (watch_is_stale: this host's Sentinel stopped polling it) is no current red: razer-laptop's frozen 11-19 home-k3s-kubeconfig-cert trip filed #high hc-1376 on 11-30 while the lease holder read OK.
watch_tripped_since() {
  local since
  ! watch_paused "$1" || return 1
  [ "$(cat "$TRIAGE_WATCH_STATE/$1.state" 2>/dev/null)" = TRIP ] && ! watch_is_stale "$TRIAGE_WATCHES/$1.yaml" "$(cat "$TRIAGE_WATCH_STATE/$1.lastrun" 2>/dev/null)" "$2" && ! watch_off "$1" || return 1
  since=$(cat "$TRIAGE_WATCH_STATE/$1.since" 2>/dev/null) || return 1
  [[ "$since" =~ ^[0-9]+$ ]] && [ $(($2 - since)) -ge "$(watch_after "$(watch_severity "$TRIAGE_WATCHES/$1.yaml")")" ] || return 1
  printf '%s\n' "$since"
}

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

# unit_reset_why <unit> <LoadState> <Transient> -> why a failed unit has nothing left to fix but its
# failed state, rc 1 when it has a cause to fix (triage_reset_gone). A transient service is a
# systemd-run job of any name, auto (run-u<N>) or --unit (hd-proof-ucp-3449, ar-6975).
unit_reset_why() {
  if [ "$2" = not-found ]; then echo 'the unit file is gone'
  elif [[ $1 == *.service && $3 == yes ]]; then echo 'a hand systemd-run with no --collect'
  else return 1; fi
}

# triage_alert_rows <since epoch> <severity> -> key, text and priority for each alert the aggregate
# watch lists, so each firing alert (name and host) has a row, a cause and
# a red item of its own, and the row closes when that alert clears (triage_retire). Rc 1 when the
# evidence lists no alert: the watch's own row then stands, so unreadable evidence hides nothing.
triage_alert_rows() {
  local alerts name id pri
  alerts=$(triage_alerts)
  [ -n "$alerts" ] || return 1
  pri=$(watch_pri "$2")
  while IFS=$'\t' read -r name id; do
    printf 'check(alert): %s %s firing\tcheck(alert): %s %s firing, %s tripped since %s, expected: no fleet=fix alert, evidence: watch-companion-loop list --long %s\t%s\n' \
      "$name" "$id" "$name" "$id" "$TRIAGE_ALERT_WATCH" "$(date -d "@$1" +%Y-%m-%d)" "$TRIAGE_ALERT_WATCH" "$pri"
  done <<<"$alerts"
  return 0
}

# triage_rows -> key, text and priority (tab-separated) for each runtime fault that persists: a
# scheduled runner whose last-outcome is FAILED or STALLED (triage_runner_rows), a failed user unit, and a Sentinel
# watch held at TRIP past TRIAGE_WATCH_AFTER, or TRIAGE_WATCH_HIGH_AFTER when high or urgent.
# FAILED, a failed unit and a high or urgent watch are #high. Sentinel stays observe-only: this
# reads its state files.
triage_rows() {
  local u res load trans f n since sev what why t unc qowner title
  t=$(now)
  triage_runner_rows
  failed_units | while IFS=$'\t' read -r u res load trans; do
    # a unit triage_reset_gone cleared (or, on a dry run, would) is no fault
    grep -qxF -- "$u" <<<"${TRIAGE_GONE:-}" && continue
    printf 'fix(unit): %s failed\tfix(unit): %s failed: %s%s\t#high\n' "$u" "$u" "${res:-unknown}" \
      "$(why=$(unit_reset_why "$u" "$load" "$trans") && echo ", $why")"
  done
  for f in "$TRIAGE_WATCH_STATE"/*.state; do
    [ -e "$f" ] || continue
    n=$(basename "$f" .state)
    since=$(watch_tripped_since "$n" "$t") || continue
    # A quarantine (`watch-companion-loop quarantine`, a line `UNTIL OWNER AT WHY` in the store's
    # watch_quarantine_dir, one record whichever machine holds the lease) names the red's owner and
    # expiry, so it files no row until UNTIL; then it is filed like any other red. It covers only the
    # reds it was taken on: one the probe names since is filed now, as the why (ar-3916).
    unc=
    if watch_quarantine_open "$n" "$t"; then
      unc=$(watch_uncovered "$TRIAGE_WATCH_STATE" "$n" | awk 'NR == 1')
      [ -n "$unc" ] || continue
      read -r _ qowner _ < "$(watch_quarantine_dir)/$n.quarantine"
    fi
    sev=$(watch_sev "$n")
    # The aggregate Alertmanager watch files one row a firing alert instead of its own.
    if [ "$n" = "$TRIAGE_ALERT_WATCH" ] && triage_alert_rows "$since" "$sev"; then continue; fi
    # `what:` is one line or a folded block whose first sentence is the healthy state
    what=$(awk '/^what:/ { sub(/^what:[[:space:]]*(>-?|\|-?)?[[:space:]]*/, ""); on = 1; if ($0 != "") print; next }
                on && /^[[:space:]]/ { sub(/^[[:space:]]+/, ""); print; next } on { exit }' "$TRIAGE_WATCHES/$n.yaml" 2>/dev/null \
      | tr '\n' ' ' | sed -E 's/\. .*/./; s/[[:space:]]+$//' | cut -c1-100)
    # The why is the first red line of the redacted evidence (sentinel-watch.sh watch_red_lines),
    # normalized, so a new pid or timestamp in it does not edit the row every pass.
    why=$({ [ -n "$unc" ] && printf '%s\n' "$unc" || watch_red_lines "$TRIAGE_WATCH_STATE/$n.out"; } | awk 'NR == 1' | log_norm | tr -d '#' | cut -c1-100)
    [ -z "$unc" ] || why+=" (not covered by the quarantine $qowner holds)"
    title=$(watch_title "$n" "$since")
    printf '%s\t%s, expected: %s%s\t%s\n' "$(watch_key "$title")" "$title" "${what:-no manifest}" \
      "${why:+, why: $why, evidence: watch-companion-loop list --long $n}" \
      "$(watch_pri "$sev")"
  done
}

# log_lines -> each readable run of the last TRIAGE_LOG_HOURS, oldest first, as "<name> TAB <err
# start>", then one "<name> TAB <err start> TAB <normalized> TAB <line>" per error line it logged.
# Each run's bytes come from its runs.jsonl err range; a range past the end of the log was rotated
# away and is no run. rc 1 when runs.jsonl cannot be read. In a triage pass (TRIAGE_LOG_READ set) it
# answers from the one read triage_snap kept, which triage_log_rows and log_recent then share.
log_lines() {
  local sd name a b f
  if [ -n "${TRIAGE_LOG_READ:-}" ]; then
    [ "$TRIAGE_LOG_READ" = 1 ] || return 1
    [ -z "$TRIAGE_LOG_LINES" ] || printf '%s\n' "$TRIAGE_LOG_LINES"
    return 0
  fi
  proof_lib && sd=$(proof_state_dir)
  [ -n "$sd" ] && [ -r "$sd/runs.jsonl" ] || return 1
  # bounded: arithmetic, one number
  jq -rs --argjson s $(($(now) - TRIAGE_LOG_HOURS * 3600)) \
    'map(select((.finished // 0) >= $s and (.err[0] | type) == "number" and (.err[1] | type) == "number"
      and .err[1] >= .err[0])) | sort_by(.finished)[] | [.name, .err[0], .err[1]] | @tsv' "$sd/runs.jsonl" 2>/dev/null |
  while IFS=$'\t' read -r name a b; do
    f="$sd/$name.stderr.log"
    [ -n "$name" ] && [ -r "$f" ] && [ "$(stat -c %s "$f")" -ge "$b" ] || continue
    printf '%s\t%s\n' "$name" "$a"
    [ "$b" -gt "$a" ] || continue
    # one dd reads the range: `tail | head -c` cut the pipe early, and under systemd (SIGPIPE
    # ignored) tail logged a Broken pipe per range into the very logs this reads
    dd if="$f" iflag=skip_bytes,count_bytes skip="$a" count=$((b - a)) status=none |
      grep -aiE -- "$TRIAGE_ERR_RE" | tr -d '\t\r' |
      while IFS= read -r line; do printf '%s\t%s\t%s\t%s\n' "$name" "$a" "$(log_norm <<<"$line")" "$line"; done
  done
  # a run with no error line ends the loop on grep's 1, which is no failure to read
  return 0
}

# log_sig <runner> <normalized line> -> the 8-hex signature a fix(logs) row key carries
log_sig() { printf '%s\t%s' "$1" "$2" | sha1sum | cut -c1-8; }

# triage_log_rows -> one row per runner stderr error signature seen in BENCH_GUARD_RECUR or more
# runs of the last TRIAGE_LOG_HOURS, one of them among the runner's newest BENCH_GUARD_RECUR readable
# runs: a cause fixed earlier in the window is not red now, and cause_tries would count its merged
# fix as one that did not hold. That many runs outlast a dispatch pass for the fastest runner, so an
# intermittent error is still seen. #high at twice the recurrence.
triage_log_rows() {
  local name norm n sample sig
  log_lines |
  awk -F'\t' -v min="$BENCH_GUARD_RECUR" '
    NF == 2 { run[$1, ++runs[$1]] = $2; next }
    { k = $1 FS $3; r[k] = $1; if (!((k, $2) in seen)) { seen[k, $2] = 1; n[k]++ } if (!(k in s)) s[k] = $4 }
    END { for (k in n) if (n[k] >= min) for (j = runs[r[k]]; j > 0 && j > runs[r[k]] - min; j--)
            if ((k, run[r[k], j]) in seen) { print k FS n[k] FS s[k]; break } }' |
  while IFS=$'\t' read -r name norm n sample; do
    sig=$(log_sig "$name" "$norm")
    # a # would read as a tag on the board
    sample=$(sed -E 's/^\[[^]]*\][[:space:]]*//; s/#/no./g' <<<"$sample" | cut -c1-80)
    printf 'fix(logs): %s error %s:\tfix(logs): %s error %s: %s\t%s\n' "$name" "$sig" "$name" "$sig" "$sample" \
      "$( [ "$n" -ge $((BENCH_GUARD_RECUR * 2)) ] && echo '#high' || echo '#low')"
  done | sort
}

# bench_red_items <epoch> -> the cc:red_now items red now and TRIAGE_WATCH_AFTER ago, the same patience a
# watch gets, because the rule has no "since" to read.
bench_red_items() {
  prom_q "cc:red_now and (cc:red_now offset ${TRIAGE_WATCH_AFTER}s)" "$1" 2>/dev/null | jq -r '.data.result[]?.metric.item // empty'
}

# triage_red_rows -> a row for each cc:red_now item with no state on this machine: reds another host
# watches, such as the voice pucks. A watch or runner with local state already has its own row.
triage_red_rows() {
  local item n
  $TRIAGE_RED_CMD "$(now)" | while IFS= read -r item; do
    [ -n "$item" ] || continue
    n=${item#* }; n=${n//_/-}
    [ -e "$TRIAGE_WATCH_STATE/$n.state" ] || [ -e "$LEDGER_CONF_DIR/$n.conf" ] && continue
    printf 'check(red): %s is red\tcheck(red): %s is red\t#low\n' "$item" "$item"
  done
}


# reds_spent -> the count of TRIAGE_SPENT_FILE, ? when no triage pass wrote it in TRIAGE_SPENT_STALE_MIN
reds_spent() {
  if [ -n "$(find "$TRIAGE_SPENT_FILE" -mmin "-$TRIAGE_SPENT_STALE_MIN" 2>/dev/null)" ]; then
    echo "reds_spent=$(grep -c . "$TRIAGE_SPENT_FILE")"
  else echo "reds_spent=?"; fi
}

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

# hold_moved <merges> -> the merges, each GitHub repo the run ledger does not list renamed to the slug
# GitHub answers for it. A merge is recorded under its repo's slug at the time, and a moved repo's
# old slug is in no list: Kblack0610/.dotfiles became kblack0610-lab/.dotfiles on 2026-12-08, and
# its merges from before then read "not in the run ledger" and were held against nothing. A repo
# that did not move, a failed read, an unreadable list, or a move to a slug the ledger does not list keeps its
# slug, which hold_reds then names.
# A repo can move again (this one moved a second time the same day), and each answer is kept (hold_memo),
# so a kept answer the ledger does not list is followed a few hops: the first move's memo alone held every
# merge under the oldest slug against the middle one, which no list names, and left reds_unfixed unread.
hold_moved() {
  local listed repo to next hop moved='{}'
  listed=$("$SCHEDULES_SYNC" repos 2>/dev/null | jq -c 'map(.repo | ascii_downcase)' 2>/dev/null) || listed=''
  [ -n "$listed" ] || { printf '%s\n' "$1"; return 0; }
  while IFS= read -r repo; do
    to=$(hold_memo "moved_${repo//\//_}" hold_moved_to "$repo") || continue
    # bounded: a repo moved more than three times, or a hop that cannot be read, keeps its slug, which hold_reds names
    for hop in 1 2 3; do
      ! jq -e --arg r "${to,,}" 'index($r)' <<<"$listed" >/dev/null || break
      next=$(hold_memo "moved_${to//\//_}" hold_moved_to "$to") || break
      to=$next
    done
    jq -e --arg r "${to,,}" 'index($r)' <<<"$listed" >/dev/null || continue
    moved=$(jq -c --arg f "$repo" --arg t "$to" '. + {($f): $t}' <<<"$moved")
  # bounded: listed is the ledger's repo list (tens of slugs), moved one pair per moved repo
  done < <(jq -r --argjson l "$listed" 'map(.repo) | unique[] | select(ascii_downcase | IN($l[]) | not)' <<<"$1")
  # bounded: one old -> new slug pair per moved repo
  jq -c --argjson m "$moved" 'map(.repo = ($m[.repo] // .repo))' <<<"$1"
}

# hold_moved_to <owner/repo> -> the slug GitHub answers for it; rc 1 when that is the same slug, so hold_memo
# keeps only a move, never a "not moved" that the repo's next move would make wrong.
hold_moved_to() {
  local to
  to=$(gh api "repos/$1" --jq .full_name 2>/dev/null) || return 1
  [ -n "$to" ] && [ "${to,,}" != "${1,,}" ] || return 1
  printf '%s\n' "$to"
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
# in last green..first red. The runs reach jq by file, since main's push runs pass the 128 KB
# one-argument limit (ar-1619).
hold_streak() {
  local repo=$1 streak=$2 near id failed sha msha m f paths hits unread=0
  local -A body
  # bounded: arithmetic, one number
  near=$(jq -c --arg repo "$repo" --slurpfile s <(printf '%s\n' "$streak") --slurpfile runs <(printf '%s\n' "$3") --argjson h "$((HOLD_HOURS * 3600))" "$JQ_LIB"'
    ($s[0].red.createdAt | ep) as $red | .[] | select(.repo == $repo)
    | . as $m | .at = (([$runs[0][] | select(.workflowPath == $s[0].red.workflowPath and .headSha == $m.sha) | .createdAt | ep] | first) // $m.at)
    | select(.at <= $red and $red - .at <= $h)' <<<"$4")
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
    hits=$(jq -c --slurpfile s <(printf '%s\n' "$streak") "$JQ_LIB"'select(.at > ($s[0].green.createdAt | ep))' <<<"$near")
  fi
  [ -n "$hits" ] || return "$unread"
  jq -cs --slurpfile s <(printf '%s\n' "$streak") --arg failed "$failed" '
    {name: "ci-\($s[0].red.headSha[0:8])-\($s[0].workflow | ascii_downcase | gsub("[^a-z0-9]+"; "-"))",
     what: "\($s[0].workflow) red at \($s[0].red.headSha[0:8])\(if $failed == "" then ", no bats file named" else ": " + ($failed | split("\n") | join(", ")) end)",
     merges: .}' <<<"$hits"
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

# hold_reaching <merges> <reach> -> each merge, a line, that changed a file of the reach in its repo;
# rc 1 when a merge's files cannot be read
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
  done < <(jq -c '.[]' <<<"$1")
  return "$rc"
}

# hold_reds <now> <queue items> -> one record a line for each red now that counts against a cleanup
# merge: {name, what, merges}. fleet-liveness counts once it is past triage's patience, so a flap
# stays out, and only against a merge liveness_reach says could reach a runner its probe names.
# A repo or run that cannot be read, or that the run ledger does not hold, says so and
# counts as nothing, and the return is 1 so a caller that needs "not red" can tell that from "unknown".
# A repo the ledger lists for its PRs alone (prs-only) has no main to guard: it is skipped quietly.
hold_reds() {
  local t=$1 merges repo runs rc streak since near hits='' reach w=fleet-liveness h=$((HOLD_HOURS * 3600)) unread=0
  # pr: and merged: are lists in step, one PR per repo (agent-land)
  merges=$(jq -c "$JQ_LIB"'[.[] | select(tagged("cleanup") and (.merged // "") != "" and (.finished | ep) != null)
    | . as $i | [(.pr | tostring | split(" ")), (.merged | tostring | split(" "))] | transpose[]
    | select((.[0] // "" | test("^[^/# ]+/[^/# ]+#[0-9]+$")) and .[1] != null)
    | {slug: $i.slug, repo: (.[0] | split("#")[0]), n: (.[0] | split("#")[1]), sha: .[1], at: ($i.finished | ep)}]' <<<"$2") || return 1
  [ "$merges" != '[]' ] || return 0
  merges=$(hold_moved "$merges") || return 1
  if since=$(watch_tripped_since "$w" "$t"); then
    # bounded: a number, flag or timestamp
    near=$(jq -c --slurpfile s <(printf '%s\n' "$since") --argjson h "$h" 'map(select(.at <= $s[0] and $s[0] - .at <= $h))' <<<"$merges")
    if [ "$near" != '[]' ]; then
      reach=$(liveness_reach) || { say "hold: cannot read the fleet-liveness probe output"; unread=1; }
      hits=$(hold_reaching "$near" "$reach") || unread=1
    fi
    [ -z "$hits" ] || jq -cs --slurpfile s <(printf '%s\n' "$since") --arg w "$w" \
      '{name: "liveness-\($s[0])", what: "\($w) tripped, evidence: watch-companion-loop list --long \($w)", merges: .}' <<<"$hits"
  fi
  while IFS= read -r repo; do
    rc=0; runs=$(hold_runs "$repo") || rc=$?
    # A prs-only repo has no runs to read by its config: nothing to hold, and not an unknown.
    [ "$rc" -ne 5 ] || continue
    if [ "$rc" -eq 3 ]; then say "hold: $repo is not in the run ledger (schedules-sync repos), so nothing guards its main"; unread=1; continue; fi
    [ "$rc" -eq 0 ] || { say "hold: cannot read the runs on $repo main"; unread=1; continue; }
    while IFS= read -r streak; do
      hold_streak "$repo" "$streak" "$runs" "$merges" || unread=1
    done < <(jq -c "$MAIN_LIVE | $MAIN_STREAKS"' | select(.green)' <<<"$runs")
  done < <(jq -r 'map(.repo) | unique[]' <<<"$merges")
  return "$unread"
}

# reds_queue_lines <now> -> the queue lines of the last REDS_DAYS, one item a line
reds_queue_lines() {
  bench_read $TRIAGE_ITEMS_CMD --since "$(date -d "@$(($1 - REDS_DAYS * 86400))" +%F)" 2>/dev/null
}

# reds_items <now> -> the queue items of the last REDS_DAYS as one array; rc 1 when unreadable.
# fleet-triage reads row holds from every item, so this one keeps them all.
reds_items() {
  reds_queue_lines "$1" | jq -cs .
}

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

# watch_since <watch> -> the epoch Sentinel's <watch>.since holds; nothing when it is missing or not a number
watch_since() { sed -n '1{/^[0-9][0-9]*$/p}' "$TRIAGE_WATCH_STATE/$1.since" 2>/dev/null; }

# watch_keys <state> -> the row key of every watch in that Sentinel state, one a line (watch_title), less a paused or off one
watch_keys() {
  local f since
  for f in "$TRIAGE_WATCH_STATE"/*.state; do
    [ -e "$f" ] && [ "$(cat "$f")" = "$1" ] || continue
    f=${f##*/}
    if watch_paused "${f%.state}" || watch_off "${f%.state}"; then continue; fi
    # its alerts are its rows (triage_alert_rows), so its own row is no live red while they are listed
    [ "$1" = TRIP ] && [ "${f%.state}" = "$TRIAGE_ALERT_WATCH" ] && [ -n "$(triage_alerts)" ] && continue
    # a row: watch's key carries its trip day; triage_retire keeps the row of one with no readable since
    since=$(watch_since "${f%.state}")
    watch_key "$(watch_title "${f%.state}" "${since:-0}")"
  done
}

# red_titles <items> -> {<title>: {area, name}} for each red item whose title parses as
# `type(area): <name> ...` with a name word, from one `notes row parse` (the grammar's home); fails, saying so,
# when the verb fails or answers short. A newline in a title reads as a space, as in reds_json.
red_titles() {
  local titles parsed
  titles=$(jq -c "$JQ_LIB"'[.[] | select(tagged("red")) | .title // .task // "" | gsub("\n"; " ")] | unique' <<<"$1") || return 1
  [ "$titles" != '[]' ] || { echo '{}'; return 0; }
  parsed=$(jq -r '.[]' <<<"$titles" | notes row parse) ||
    { say "reds: notes row parse failed (an old notes? notes-bootstrap --build-only)"; return 1; }
  # titles grows with the queue, past the 128 KB one argument can carry (reds_json): it comes in as a file
  jq -cRn --slurpfile t <(printf '%s\n' "$titles") '$t[0] as $t | [inputs | split("\t")] as $p
      | if ($p | length) != ($t | length) then error("short") else . end
      | [range($t | length) as $i | select($p[$i][3] == "1")
         | {key: $t[$i], value: {area: $p[$i][1], name: ([$p[$i][2] | capture("^(?<n>[^ ,;]+)").n][0])}}
         | select(.value.name != null)] | from_entries' <<<"$parsed" ||
    { say "reds: notes row parse answered short, or jq failed (its error is above)"; return 1; }
}

# routed_titles <items> -> {<title>: <outcome>} for each red item whose row TRIAGE_ROUTES sends to
# alert ("alert route": its owner item files the human's part as one ask and fixes what is not
# theirs) or to owned:<row> ("owned": that row is the red's owner, as triage reads both, triage.sh
# cause_tries), so no merge alone clears it.
# A closed owner row is routes_unresolved's to flag, as triage still reads the route as owned.
routed_titles() {
  jq -r "$JQ_LIB"'.[] | select(tagged("red")) | .title // .task // "" | gsub("\n"; " ")' <<<"$1" | sort -u |
    while IFS= read -r title; do
      triage_line "$title" || continue
      case "$route" in
        alert) jq -cn --arg k "$title" '{($k): "alert route"}' ;;
        owned:?*) jq -cn --arg k "$title" '{($k): "owned"}' ;;
      esac
    done | jq -cs 'add // {}'
}

# quarantined_watches <now> -> {<watch>: <taken epoch>} for each watch a live quarantine holds at <now>
# (watch_quarantined: open, and covering every red line): its red waits on the owner the quarantine
# names. The taken epoch is the quarantine's AT field, so a fix that merged after it still counts.
quarantined_watches() {
  local f n at
  for f in "$(watch_quarantine_dir)"/*.quarantine; do
    [ -e "$f" ] || continue
    n=${f##*/} n=${n%.quarantine}
    watch_quarantined "$TRIAGE_WATCH_STATE" "$n" "$1" || continue
    read -r _ _ at _ < "$f"
    # bounded: a number, flag or timestamp
    [[ "$at" =~ ^[0-9]+$ ]] && jq -cn --arg n "$n" --argjson at "$at" '{($n): $at}'
  done | jq -cs 'add // {}'
}

# watch_trips -> {<watch>: <epoch>}: when each watch last tripped, from its .since file (0 when unreadable)
watch_trips() {
  local f n watches='{}'
  for f in "$TRIAGE_WATCH_STATE"/*.since; do
    [ -e "$f" ] || continue
    n=${f##*/} n=${n%.since}
    watches=$(jq -c --arg n "$n" --arg s "$(cat "$f")" '. + {($n): ($s | tonumber? // 0)}' <<<"$watches")
  done
  printf '%s\n' "$watches"
}

# came_back: over reds_json's rows, a "fixed" one the same red was queued again after reads "came back", whether or
# not it is red at this moment (the loop that left fleet-bottleneck 9 "fixed" merges in 7 days, 2026-12-07).
REDS_CAME_BACK_JQ='def came_back: . as $all | map(((.finished | ep) // 0) as $f | . as $i
  | if .outcome == "fixed" and $f > 0 and any($all[]; .red == $i.red and ((.queued | ep) // 0) > $f)
    then .outcome = "came back" else . end);'

# reds_json <now> -> one JSON object a line per red queue item queued in the last REDS_DAYS, then
# per merged cleanup item (cleanup: true, its outcome the hold: the reds line of the usage above): what
# was red, its cause, when it was queued and finished, its PR and merge, and its outcome. A merged
# fix is "fixed" only while nothing it was queued for is red now and no later item was queued for the same red
# (came_back); either is "came back", red the whole time is "still red", red now with its row routed
# to alert is "alert route" (its owner item files the ask and fixes the rest, so a merge alone does not clear it), and
# red now with its row routed to owned:<row>, or its watch held by a live quarantine taken after the
# merge, is "owned" (its owner is that row or the quarantine's, so no merge of this item clears it).
# Each red row also names its item's board row id (row, the ticket) and session, and a fix in hand (queued or fixing) its due epoch,
# which the overviews read as past its ETA (hub_core::alerts). Counted, never judged.
# Returns 3 after its rows when a cleanup hold could not be read (hold_reds said which): a red that
# hold should key may be missing from live, so a fix can read fixed while its red is not gone.
reds_json() {
  local t="$1" items holds live watches parsed alerted quarantined partial=0
  items=$(red_cleanup_items "$t") || { say "reds: cannot read the queue ($TRIAGE_ITEMS_CMD)"; return 1; }
  parsed=$(red_titles "$items") || return 1
  alerted=$(routed_titles "$items") || return 1
  quarantined=$(quarantined_watches "$t") || return 1
  holds=$(hold_reds "$t" "$items" | jq -cs .) || partial=3
  live=$(reds_live "$(jq -c '.[]' <<<"$holds")" | sort -u | jq -Rsc 'split("\n") | map(select(. != ""))')
  watches=$(watch_trips)
  # bounded: a number, flag or timestamp; arithmetic, one number; a numeric setting
  jq -c --slurpfile live <(printf '%s\n' "$live") --slurpfile w <(printf '%s\n' "$watches") \
    --slurpfile holds <(printf '%s\n' "$holds") --argjson clock "$t" \
    --slurpfile parsed <(printf '%s\n' "$parsed") --slurpfile alerted <(printf '%s\n' "$alerted") \
    --slurpfile quarantined <(printf '%s\n' "$quarantined") \
    --argjson h "$((HOLD_HOURS * 3600))" --argjson n "$REDS_ETA_SAMPLES" "$JQ_LIB"'
    # each grows with the queue or the watches, past the 128 KB one argument can carry: they come in as files
    $live[0] as $live | $w[0] as $w | $holds[0] as $holds | $parsed[0] as $parsed | $alerted[0] as $alerted | $quarantined[0] as $quarantined
    | def title: .title // .task // "";
    # the board row the item works as, its id alone (ar-5133): its row:, else the row it was promoted from (agent-queue item_row)
    def rowid: (.row // "") as $r | (.from // "") as $f
        | (if $r != "" then $r elif ($f | startswith("board:")) then ($f | ltrimstr("board:")) else "" end)
        | (split(":") | last // "") | if . == "" then null else . end;
    ([$holds[].merges[].slug]) as $went
    | ([.[] | select(tagged("red")) | title | select(startswith("fix(hold): "))]) as $held
    | ([.[] | select(tagged("cleanup") and (tagged("red") | not) and (.merged // "") != "")
        | {slug, row: rowid, project: (.project // ""), red: ("cleanup " + (title[0:60])), cause: null, state, queued, finished, pr, merged,
           fix_min: null, cleanup: true,
           outcome: (.slug as $s | if $s | IN($went[]) then "went red"
                     elif any($held[]; contains(" \($s) (")) then "recovered"
                     elif $clock - ((.finished | ep) // 0) < $h then "holding" else "held" end)}]) as $cleanups
    | [.[] | select(tagged("red")) | title as $t
    | ($parsed[$t | gsub("\n"; " ")] // {}) as $r
    | ((" " + (.tags // "") + " ") | capture(" cause:(?<c>[^ ]+) ").c // null) as $cause
    | ([$live[] as $k | select($t | startswith($k))] | length > 0) as $red
    | (.finished | ep) as $fin
    | {slug, row: rowid, project: (.project // ""), red: (if $r.name then "\($r.area) \($r.name)" else $t[0:60] end), cause: $cause, state,
       session, queued, finished, pr, merged,
       fix_min: (if .merged != null and $fin != null and (.queued | ep) != null then ((($fin - (.queued | ep)) / 60) | floor) else null end),
       outcome: (
         if .state == "queued" then "queued"
         elif .state != "done" then "fixing"
         elif .merged != null then
           (if $red | not then "fixed"
            elif $alerted[$t | gsub("\n"; " ")] != null then $alerted[$t | gsub("\n"; " ")]
            elif $r.area == "watch" and $fin != null and ($quarantined[$r.name] // 0) > $fin then "owned"
            elif $r.area == "watch" and $fin != null and ($w[$r.name] // 0) > $fin then "came back"
            else "still red" end)
         elif .status == "cancelled" then "cancelled"
         elif .pr != null then "needs merge"
         elif .status == "ok" then "cleared"
         else "no fix" end)}] | '"$REDS_CAME_BACK_JQ"' came_back as $reds
    # A fix in hand is due once it has taken as long as 9 in 10 of the window'"'"'s merged fixes did
    # (nearest rank), counted from when it was queued; fewer than $n merged fixes give no due time.
    | ([$reds[] | .fix_min // empty] | sort) as $m
    | (if ($m | length) >= $n then $m[((($m | length) * 0.9) | ceil) - 1] else null end) as $p90
    | ($reds[] | . + {due: (if $p90 != null and (.outcome == "queued" or .outcome == "fixing") and (.queued | ep) != null
                             then (.queued | ep) + $p90 * 60 else null end)}), $cleanups[]' <<<"$items" || return 1
  return "$partial"
}

# reds_counts <now> -> the KPI lines: merged fixes whose red is back or never went (reds_unfixed),
# and the median minutes from queued to merged (red_fix_min_p50), ? when the queue cannot be read;
# reds_unfixed alone is ? when a cleanup hold cannot be (reds_json returns 3), since it reads what is red now
reds_counts() {
  local rows rc=0
  rows=$(reds_json "$1" | jq -cs .) || rc=$?
  [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] || { echo "reds_unfixed=?"; echo "red_fix_min_p50=?"; return 0; }
  # bounded: a numeric setting; a number, flag or timestamp
  jq -r --argjson fix "$FIX_SINCE" --argjson part "$rc" "$JQ_LIB"'"reds_unfixed=\(if $part != 0 then "?" else [.[] | select((.outcome == "still red" or .outcome == "came back")
      and ((.finished | ep) // $fix) >= $fix)] | length end)",
    "red_fix_min_p50=\([.[] | .fix_min // empty] | sort | if length == 0 then "?" else .[(length - 1) / 2 | floor] end)"' <<<"$rows"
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
    local u="unreadable: a cleanup hold could not be read, so a fix below may read fixed while its red is live"
    if [ "$json" = 1 ]; then echo "$u" >&2; else echo "$u"; fi
  fi
  if [ "$json" = 1 ]; then [ -z "$rows" ] || printf '%s\n' "$rows"; return 0; fi
  [ -n "$rows" ] || { echo "no red fix queued in the last $REDS_DAYS days"; return 0; }
  # looping: a red queued again after TRIAGE_CAUSE_BACKS or more of its items closed ok (no cancelled, no-fix or
  # unmerged-PR close, which cause_backs does not count either), the loop triage gives one owner
  # bounded: a count setting
  jq -rs --arg d "$REDS_DAYS" --argjson b "$TRIAGE_CAUSE_BACKS" "$JQ_LIB"'
    def words: group_by(.outcome) | map("\(length) \(.[0].outcome)") | join(", ");
    map(select(.cleanup | not)) as $f | map(select(.cleanup)) as $c
    | ([$f | group_by(.red)[] | . as $g
        | select([.[] | ((.finished | ep) // 0) as $e | select(.state == "done" and (.outcome | IN("cancelled", "no fix", "needs merge") | not) and $e > 0 and any($g[]; ((.queued | ep) // 0) > $e))] | length >= $b)
        | "\(.[0].red) \(length)"] | sort_by(split(" ") | last | -tonumber)) as $loops
    | (if $f == [] then empty else "\($f | length) red fix\(if ($f | length) == 1 then "" else "es" end) in \($d)d: \($f | words)" end),
    (if $loops == [] then empty else "looping (queued again after \($b) or more closes): \($loops | join(", "))" end),
    (if $c == [] then empty else "\($c | length) cleanup merge\(if ($c | length) == 1 then "" else "s" end) in \($d)d: \($c | words)" end),
    "", "| item | red | outcome | queued | fix min | PR |", "|---|---|---|---|---|---|",
    (.[] | "| \(.slug) | \(.red) | \(.outcome) | \(.queued // "-" | .[0:16]) | \(.fix_min // "-") | \(.pr // "-") |")' <<<"$rows"
}
