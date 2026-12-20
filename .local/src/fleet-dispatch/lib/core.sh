# shellcheck shell=bash
# fleet-dispatch lib/core.sh: The shared vocabulary every other concern uses: the conf load, say and logline, repo and item lookups, the harness and canary predicates, runnable and next_items, the lease guard and the main verb dispatch (item-tier).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# scratch_run <dir> <fn> -- run <fn> (it sees the caller's locals), then remove the scratch <dir> however it ended, with <fn>'s
# status. Not a RETURN trap: a traced test run (tests/run-bats.sh FN_TRACE) owns that trap, and under its functrace one
# would fire on every nested return (tests/lint.sh rule 8). The `||` turns set -e off inside <fn>; fleet-dispatch runs
# without it (set -uo pipefail), so <fn> runs as it did under the trap.
scratch_run() {
  local _scratch_rc=0
  "$2" || _scratch_rc=$?
  rm -rf "$1"
  return "$_scratch_rc"
}

# dispatch_conf_load -- set each DISPATCH_* the environment does not from its live dispatch.* setting, else the
# conf line (dispatch_conf_pairs), then exit 78 (EX_CONFIG) when any of DISPATCH_CONF_KEYS is still unset or an
# override row is malformed
dispatch_conf_load() {
  local k v pairs missing=()
  pairs=$(dispatch_conf_pairs "$DISPATCH_CONF") || exit "$EX_CONFIG"
  while IFS='=' read -r k v; do
    [ -z "$k" ] || [ -n "${!k+x}" ] || printf -v "$k" '%s' "$v"
  done <<<"$pairs"
  for k in "${DISPATCH_CONF_KEYS[@]}"; do [ -n "${!k+x}" ] || missing+=("$k"); done
  if [ "${#missing[@]}" -gt 0 ]; then
    printf 'fleet-dispatch: %s does not set %s (each a bare KEY=VALUE line, no trailing comment); that conf is the one home of the dispatch tuning and the code holds no default\n' \
      "$DISPATCH_CONF" "${missing[*]}" >&2
    exit "$EX_CONFIG"
  fi
  # DISPATCH_OFF_PROJECTS, DISPATCH_BACKFILL_PROJECTS and DISPATCH_CORE_PROJECTS are the project pages' tags, unless
  # the environment or the conf sets them: the same settings as the conf's keys, from another home, so they are set the same way.
  if [ -z "${DISPATCH_OFF_PROJECTS+x}" ] || [ -z "${DISPATCH_BACKFILL_PROJECTS+x}" ] || [ -z "${DISPATCH_CORE_PROJECTS+x}" ]; then
    local sw
    sw=$(dispatch_switches) || exit "$EX_CONFIG"
    [ -n "${DISPATCH_OFF_PROJECTS+x}" ] ||
      printf -v DISPATCH_OFF_PROJECTS '%s' "$(dispatch_switches_off <<<"$sw")"
    [ -n "${DISPATCH_BACKFILL_PROJECTS+x}" ] ||
      printf -v DISPATCH_BACKFILL_PROJECTS '%s' "$(dispatch_switches_backfill <<<"$sw")"
    [ -n "${DISPATCH_CORE_PROJECTS+x}" ] ||
      printf -v DISPATCH_CORE_PROJECTS '%s' "$(dispatch_switches_core <<<"$sw")"
  fi
}

SAY_PREFIX='fleet-dispatch'; . "$SPLIT_BIN/../lib/say.sh"   # say
# The ops ported to Rust (fleet/src/dispatch/cli.rs lists them); exit 64 is an op this build lacks.
dispatch_store() { "$SPLIT_BIN/fleet-dispatch" store "$@"; }
# shellcheck source=../../../lib/dispatch-conf.sh
. "$SPLIT_BIN/../lib/dispatch-conf.sh"   # dispatch_conf_pairs, dispatch_switches, dispatch_off_project (dispatch_conf_load, off_project)
# The Claude accounts file, read by agent-core's account.rs through the one tool dispatch may call:
# accounts -> "name US dir" per account (dir empty for the main one); name_of <dir> -> the account= a start
# records (the dir itself, `default` for none).
accounts() { agent-queue store accounts; }
name_of() { agent-queue store account-name "$1"; }

# logline <text> -- an operational line to the journal (`journalctl --user -t fleet-dispatch`). A decision with a
# reader is a chain event (dispatch_event, skip_event), never a logline.
logline() { logger -t fleet-dispatch -- "$*" 2>/dev/null || :; }

# wake_take WHO WHAT -> one wake from the shared budget (agent-core wake take): 0 taken, 1 no room, 2 the
# budget unreadable, 127 no agent-core. Once one take refuses, every later take of this process refuses
# with the same code without asking: a pass's later wakes (restore, preempt, PR unparks) read the same
# HOLD or spent batch. WAKE_REFUSED holds the code; wake_words says it.
WAKE_REFUSED=0
wake_take() {
  [ "$WAKE_REFUSED" = 0 ] || return "$WAKE_REFUSED"
  agent-core wake take "$@" && return 0
  WAKE_REFUSED=$?
  return "$WAKE_REFUSED"
}
wake_words() {
  case $WAKE_REFUSED in
    1) echo "waits for the wake budget" ;;
    127) echo "waits: agent-core is not on PATH, so the wake budget cannot be read" ;;
    *) echo "waits: the wake budget is unreadable (agent-core wake take exit $WAKE_REFUSED)" ;;
  esac
}

# stores_fresh board|queue [<line>] -- the stores a caller reads hold origin as of now, once a process (FRESH_BOARD, FRESH_QUEUE).
# `board` is fill's: the board in ~/.notes and the queue in ~/.agent, since a clone behind origin promotes a row another host just
# gated (#at/) or started (ar-5954). `queue` is reap's, the agent store alone: an item a peer host's session closed ok reads
# closed here, not running, where a reap that fails the stale running copy makes a second close of it, a merge conflict that
# stops the peer's sync (ar-4091), and a notes remote that is down is no reason to leave it. Each store runs `store-sync fresh`,
# side by side, each bounded by WORKER_PULL_SECS: the exit is the verdict (the fetched origin tip is in HEAD), read from the
# clone, never from the age of a sync.log line. Origin already in HEAD costs a fetch; otherwise it merges with the backup push
# skipped, which a full sync waited on for minutes while GitHub refused two 160 MB bundles, so fill held 33 passes and its queue
# drained (2026-12-08, ar-8263). <line> is logged once when the answer is no.
stores_fresh() {
  local var="FRESH_${1^^}" pa pn ok=1
  if [ -z "${!var:-}" ]; then
    timeout "$WORKER_PULL_SECS" store-sync fresh </dev/null >/dev/null 2>&1 & pa=$!
    if [ "$1" = board ]; then timeout "$WORKER_PULL_SECS" store-sync --store notes fresh </dev/null >/dev/null 2>&1 & pn=$!; fi
    wait "$pa" || ok=0
    [ -z "${pn:-}" ] || wait "$pn" || ok=0
    if [ "$ok" = 1 ]; then printf -v "$var" yes; else printf -v "$var" no; [ -z "${2:-}" ] || logline "$2"; fi
  fi
  [ "${!var}" = yes ]
}

stage_of() {
  [ -n "$LAB_STAGES" ] || { say "notes projects --stages printed nothing: no project stage can be read"; return 1; }
  local page
  page=$(lab_front_page "$(dirname "$1")") || return 1
  # shellcheck disable=SC2086 # the ladder is a word list on purpose
  lab_head_tag "$page" $LAB_STAGES
}

# dispatchable <stage>: agents build from dev on; a draft is still a concept (only its stage rollup row and the rows under it
# dispatch, draft_scope), and no stage is a question for the human, so it gets no session.
dispatchable() { lab_stage_at_least "$1" dev; }

# stage_scope <stage> -> rc 0 when the project dispatches, printing 1 for a stage below dev (a draft), which takes only its stage
# rollup row and the rows under it (draft_scope) and nothing for the rest. The stage gate refuses a move up while that row's gaps
# stand, so a draft that dispatched nothing could never reach dev (ar-7190). No stage is not on the ladder: still the human's.
stage_scope() {
  dispatchable "$1" && return 0
  lab_stage_at_least "$1" "${LAB_STAGES%% *}" && echo 1
}

# draft_scope <board: "<id>\t<row text>" lines> -> the ids a draft project's board dispatches, one a line: its stage rollup rows
# and every row under one by `#of/`. A rollup is `chore(<area>): meet the <target> stage standard` (project-stage-check files it
# `chore(stage)`; an older reconcile wrote the first gap's area, mkt-32). It is a parent once a child is filed under it, and
# dispatch skips a parent, so the rollup alone left the draft's rows idle (ar-7218: gungan gs-4 over gs-18). Agent lane only: the
# rollup is filed there, and a board is read a lane at a time. A closed rollup scopes nothing.
draft_scope() {
  awk -F'\t' '
    { t = $2; sub(/^- \[.\] /, "", t)
      if ($2 !~ /^- \[[xX]\]/ && t ~ /^chore\([^)]*\): meet the [a-z]+ stage standard/) in_scope[$1] = 1
      if (match(tolower(t), /#of\/[a-z]+-[0-9]+/)) up[$1] = tolower(substr(t, RSTART + 4, RLENGTH - 4)) }
    END { do { n = 0; for (k in up) if (!(k in in_scope) && (up[k] in in_scope)) { in_scope[k] = 1; n = 1 } } while (n)
          for (k in in_scope) print k }' <<<"$1"
}

# in_draft_scope <scope: draft_scope's ids> <id> -> rc 0 when the id is one of them.
in_draft_scope() { [[ $'\n'"$1"$'\n' == *$'\n'"$2"$'\n'* ]]; }

# off_project <project> -> why the project dispatches nothing whatever its stage, nothing when it may:
# it is on DISPATCH_OFF_PROJECTS, or on DISPATCH_BACKFILL_PROJECTS while BACKFILL_OPEN is unset (a pass sets it
# only when no other board had a row that qualifies, backfill_fill). candidates, t3_rows, take_epic and covered
# read it; the one off list.
off_project() {
  if dispatch_off_project "$DISPATCH_OFF_PROJECTS" "$1"; then
    echo "no worker covers $1: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human"
  elif [ -z "${BACKFILL_OPEN:-}" ] && dispatch_off_project "${DISPATCH_BACKFILL_PROJECTS:-}" "$1"; then
    echo "backfill: $1 waits until other boards have no row (#dispatch/backfill)"
  fi
}

# in_repo_dir <cwd> <repo> -- rc 0 when cwd is that checkout or the root of one of its git worktrees, so
# a start (cwd is the repo, wt new cuts the worktree) and a resume (cwd is the worktree the run left) pass
# the same check. A subdirectory, another repo and an unreadable path are rc 1. The git probe only runs
# when the paths differ, so a repo that is no git checkout still matches itself; an empty path (an unmapped
# project) never matches, and the probes drop an inherited GIT_DIR so -C is what they answer for.
in_repo_dir() {
  local c r cc rc ct
  [ -n "$1" ] && [ -n "$2" ] || return 1
  c=$(realpath -m -- "$1") r=$(realpath -m -- "$2")
  [ "$c" != "$r" ] || return 0
  [ -d "$c" ] && [ -d "$r" ] || return 1
  ct=$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR git -C "$c" rev-parse --show-toplevel 2>/dev/null) && [ "$(realpath -m -- "$ct")" = "$c" ] || return 1
  cc=$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR git -C "$c" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) &&
    rc=$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR git -C "$r" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 1
  [ "$(realpath -m -- "$cc")" = "$(realpath -m -- "$rc")" ]
}

# pr_fj <item json> <pr ref> -> host/owner/repo when <pr ref> is a Forgejo PR, read as reap reads it (so_ref_forgejo
# on the ref's checkout, or the project map's forgejo slug with none), else nothing. A brief that names gh for it
# reads the GitHub mirror, whose same number is another PR (ar-6518). A forge it cannot read (so_ref_forgejo past
# rc 2: an unbuilt fleet-forge) is that rc, never gh: the brief says so (pr_fj_unread). rc 2, a Forgejo-canonical
# clone with no listed remote, keeps the ref's GitHub reading, as before.
pr_fj() {
  local fj rc=0
  [[ "$2" == */*#* ]] || return 0
  fj=$(so_ref_forgejo "$2" "$(so_pr_dir "$2" "$(jq -r '.project // ""' <<<"$1")")" 2>/dev/null) || rc=$?
  case $rc in 0) printf '%s\n' "$fj" ;; 1 | 2) ;; *) return "$rc" ;; esac
}

# pr_fj_unread <rc> -> the brief's checkout words for a PR whose forge pr_fj could not read.
pr_fj_unread() { printf '%s' "which forge it is on could not be read here (pr_fj rc $1), so find that first (git remote -v of its checkout) and use gh only for a GitHub one: gh reads the GitHub mirror, whose same number is another PR"; }

# The brief wording for a Forgejo PR, <fj> host/owner/repo and <N> its number; the token always reaches curl on
# its stdin, never its argv, where ps shows it.
# fj_pr_read <fj> <N> -> the command that prints its title, body, state, head and base.
fj_pr_read() {
  printf '%s' "\`printf 'header = \"Authorization: token %s\"\\n' \"\$(forgejo-token)\" | curl -s -K - https://${1%%/*}/api/v1/repos/${1#*/}/pulls/$2 | jq '{title, body, state, head: .head.ref, sha: .head.sha, base: .base.ref}'\`; the token goes in on curl's stdin, never its argv"
}
# fj_pr_checkout <fj> <N> -> how to check out its head branch to push to.
fj_pr_checkout() {
  printf '%s' "git fetch <remote> <head> && git worktree add ~/.worktrees/<repo>-<head> -b <head> <remote>/<head>, where <remote> is this checkout's remote on ${1%%/*} (git remote -v) and <head> is .head.ref from $(fj_pr_read "$1" "$2")"
}
# fj_pr_close <fj> <N> <slug> -> how to comment on it and close it: the close waits on the comment's 201, so a
# refused comment (a token without write:issue, ar-9994) or a refused close fails the item, never a silent one.
fj_pr_close() {
  printf '%s' "through the Forgejo API, the token on curl's stdin as in the read: POST https://${1%%/*}/api/v1/repos/${1#*/}/issues/$2/comments with {\"body\": \"<reason>\"}, reading its HTTP status (curl -w '%{http_code}'); only when that POST returns 201, PATCH https://${1%%/*}/api/v1/repos/${1#*/}/pulls/$2 with {\"state\": \"closed\"}, reading its status the same way. On any other POST status do not PATCH, and on a PATCH status other than 200: the PR is still open, so end the item naming that status, agent-queue move $3 done --status failed --why \"Forgejo <POST comment|PATCH close> on #$2 returned <status>, PR left open\""
}

# dispatch_event <action> <project> <text> [record flags...] -> this runner's start, reap, requeue or
# rerun on the chain log; it has no queue item or session of its own, so it names itself. Its other
# steps go under their own stage of the registry (flow.json): promote_event, settle_event. An event naming a
# queue item names its board row too (chain_event_row, ar-10586); a caller that holds the item passes --id itself.
dispatch_event() { chain_event_row dispatch "$@" --by fleet-dispatch; }
# promote_event <action> <project> <text> [record flags...] -> a row promoted (board -> queue) or refused.
promote_event() { chain_event promote "$@" --by fleet-dispatch; }
# settle_event <project> <text> [record flags...] -> a row closed or handed back once its item ended
# (merged -> done), which the registry folds into the land stage.
settle_event() { chain_event land settled "$@" --by fleet-dispatch; }

# skip_event <project> <text> --id <row> | --item <slug> <gate id> [judge_call] -> the row or item waits on <gate id>,
# one `skipped` event with the why "gate=<id>[ judge_call=<hex>]". Its callers write it on a change of gate only:
# row_skips for rows, item_skip for items. An id not in DISPATCH_GATES, the closed list, is said and writes nothing.
skip_event() {
  local gate=$5 call=${6:-}
  awk -F'\t' -v g="$gate" '!/^#/ && $1 == g { f = 1 } END { exit !f }' "$DISPATCH_GATES" 2>/dev/null ||
    { say "skipped: gate $gate is not in $DISPATCH_GATES, no event for $4"; return 1; }
  dispatch_event skipped "$1" "$2" "$3" "$4" --why "gate=$gate${call:+ judge_call=$call}"
}

# item_skip <item json> <gate id> [text] [cause] -- the queued item waits on <gate id>: recorded in PASS_HELD with <cause>
# (default the gate id) on every call, and a skipped event when that is not the gate its last one named (ITEM_SKIPS), so
# an item held pass after pass writes one event a gate. A dry run writes nothing.
# The file is read at each call, not cached: a start (item_skip_clear) runs in its own process.
item_skip() {
  [ "${DRY:-0}" != 1 ] || return 0   # mechanism: DRY is a dry run's own mark, never a setting
  local slug; slug=$(jq -r '.slug // ""' <<<"$1")
  [ -n "$slug" ] || return 0
  pass_held "$slug" "$2" "${4:-$2}"
  [ "$(awk -F'\t' -v s="$slug" '$1 == s { print $2 }' "$ITEM_SKIPS" 2>/dev/null)" != "$2" ] || return 0
  skip_event "$(jq -r '.project // ""' <<<"$1")" "${3:-$(item_headline "$1")}" --item "$slug" "$2" || return 0
  item_skips_put "$slug" "$2"
}
# pass_held <slug> <gate id> <cause> -- one line in PASS_HELD: the pass's own count of what it held and why, which headroom
# reads as held_by. An append of one short line, so the round's launch subshells write beside each other.
pass_held() {
  mkdir -p "${PASS_HELD%/*}" 2>/dev/null && printf '%s\t%s\t%s\n' "$1" "$2" "${3//$'\t'/ }" >> "$PASS_HELD" || true
}
# head_skip <gate id> [queued items] -- a pass-wide stop: the queue head waits on <gate id>. rc 1, said on stderr,
# when the queue cannot be read: no head is marked.
head_skip() {
  local q=${2:-}
  [ -n "$q" ] || { pass_queue && q=$NEXT_QUEUED; } || { echo "head_skip: the queue's runnable items could not be read, so no item is marked held on $1" >&2; return 1; }
  [ -z "$q" ] || item_skip "$(head -n 1 <<<"$q")" "$1"
  return 0   # rc 1 is the unreadable queue alone: a stamp item_skip could not write fails no pass, as before ar-10502
}
# full_skip <queued items> <units gap> -- the fleet is full: the queue head waits on run units, or on the pace target.
full_skip() { head_skip "$([ "$2" -gt 0 ] && echo units || echo pace)" "${1:-}"; }
# item_skip_clear <slug> -- the item started: a later hold is a new gate.
item_skip_clear() { ! grep -q "^$1"$'\t' "$ITEM_SKIPS" 2>/dev/null || item_skips_put "$1"; }
# item_skips_put <slug> [gate id] -- the slug's stamp set to <gate id>, or dropped with none. A stamp 30 days old goes:
# its item ended, or it still waits on that gate and writes the event again. The read and rewrite hold
# "$ITEM_SKIPS.lock": a round's launches (start_items) clear their stamps at once, a kick writes beside a pass,
# and the temp file is this process's own ($BASHPID: a launch subshell shares its parent's $$).
item_skips_put() {
  mkdir -p "${ITEM_SKIPS%/*}" || return 0
  (
    flock -w 30 9 || { say "item skips: $ITEM_SKIPS.lock held 30 s, the stamp of $1 is not written"; exit 0; }
    { awk -F'\t' -v s="$1" -v cut="$(( $(date +%s) - 30 * 86400 ))" '$1 != s && $3 >= cut' "$ITEM_SKIPS" 2>/dev/null
      [ -z "${2:-}" ] || printf '%s\t%s\t%s\n' "$1" "$2" "$(date +%s)"; } > "$ITEM_SKIPS.$BASHPID" && mv -f "$ITEM_SKIPS.$BASHPID" "$ITEM_SKIPS"
  ) 9>"$ITEM_SKIPS.lock"
}

row_tier() { row_tier_set "$1" || return 1; echo "$TIER"; }

load_kinds() {
  local k r e on x c doc
  [ "$KINDS_LOADED" = 1 ] && return 0
  KINDS_LOADED=1
  [ -r "$DISPATCH_KINDS" ] || { say "no kind registry at $DISPATCH_KINDS: every kind ranks alike and dispatches"; return 0; }
  # The file with each live kinds.<kind>.enabled setting laid over it; fill and row-state read KIND_ON, so a
  # kind turned off by hand moves its rows in the same pass.
  doc=$(settings_json_overlay kinds "$DISPATCH_KINDS") || exit "$EX_CONFIG"
  # "-" stands for empty, because read collapses empty tab fields; join, not @tsv, so a cleanup
  # pattern keeps its backslashes.
  while IFS=$'\t' read -r k r e on x c; do
    KIND_RANK[$k]=$r KIND_ENTRY[$k]=${e#-} KIND_ON[$k]=$on KIND_EXIT[$k]=${x#-}
    KIND_CLEANUP[$k]=${c#-}
  done < <(jq -r 'def d: if . == "" then "-" else . end;
    to_entries[] | [.key, (.value.rank // 1), (.value.entry // "" | d), (.value.enabled // false),
      (.value.exit // "" | d),
      (.value.cleanup // false | if . == true then "true" elif type == "string" then d else "-" end)]
    | map(tostring | gsub("[\t\n]"; " ")) | join("\t")' <<<"$doc")
}

# load_tier3_policy: DISPATCH_T3_SKIP, DISPATCH_T3_SKIP_WORDS, DISPATCH_T3_AUTHPR, DISPATCH_T3_OBSERVER and
# DISPATCH_CLEANUP_NOT from classes.json `tier3` (skip, skip_words, authpr, observer, cleanup_not); a value already in
# the environment wins. An empty regex matches every row, so a registry that lacks skip, observer or cleanup_not stops
# the run (78) instead of skipping or ranking every row; an empty skip_words or authpr is off.
#  - skip: the human-merge list fill never promotes, whatever the judge says, matched against a row's kind
#    (`kind/<kind>`) and each of its tags (`#needs/human-merge`) one by one, never its words (t3_skip_into). Release cuts,
#    secrets and auth, production data migrations (ask BwiKfB, 2026-11-21), money (the go hard gate), a device or
#    the human's own machine: the row carries #needs/human-merge. Case-insensitive ERE.
#  - skip_words: the title words that list matched before it read tags (they held about 60 rows that were agent
#    work, plan show-me-all-347-keen-karp P5), kept until the human answers ask RZ6TvB.
#  - authpr: the auth words of skip_words, matched (case-insensitive ERE) against each skip_words match. A row whose
#    every match is one is an auth row, which policy.md's auth-pr rule may still start as a PR the human merges
#    (authpr_row); a skip tag or kind holds it all the same.
#  - observer: an improvement row (`#kpi/<k>`, filed by `fleet-bench improve`) or a typed finding retro and
#    triage file. jq (Oniguruma) regex, matched case-insensitively against the row body.
#  - cleanup_not: a row that touches what policy.md's tier 3 calls shared infrastructure is never cleanup,
#    whatever its kind (review of #1222, 2026-11-06). Matched case-blind.
load_tier3_policy() {
  local s w o c a
  if [ -z "${DISPATCH_T3_SKIP:-}" ] || [ -z "${DISPATCH_T3_SKIP_WORDS+x}" ] || [ -z "${DISPATCH_T3_OBSERVER:-}" ] ||
    [ -z "${DISPATCH_CLEANUP_NOT:-}" ] || [ -z "${DISPATCH_T3_AUTHPR+x}" ]; then
    IFS=$'\001' read -r s w o c a < <(jq -j '.tier3 | (.skip // ""), "\u0001", (.skip_words // ""), "\u0001", (.observer // ""), "\u0001", (.cleanup_not // ""), "\u0001", (.authpr // "")' "$DISPATCH_CLASSES")
    : "${DISPATCH_T3_SKIP:=$s}" "${DISPATCH_T3_SKIP_WORDS=$w}" "${DISPATCH_T3_OBSERVER:=$o}" "${DISPATCH_CLEANUP_NOT:=$c}" "${DISPATCH_T3_AUTHPR=$a}"
  fi
  [ -n "$DISPATCH_T3_SKIP" ] && [ -n "$DISPATCH_T3_OBSERVER" ] && [ -n "$DISPATCH_CLEANUP_NOT" ] ||
    { echo "fleet-dispatch: tier3 skip, observer and cleanup_not are not all set in $DISPATCH_CLASSES" >&2; exit "$EX_CONFIG"; }
}

row_kind_set() {
  KIND=''
  [ -n "$1" ] || return 0
  if [ -n "${ROW_KIND[$1]+x}" ]; then KIND=${ROW_KIND[$1]}
  elif KIND=$(printf '%s\n' "${1//$'\n'/ }" | notes row parse 2>/dev/null | cut -f1); then ROW_KIND[$1]=$KIND
  else KIND=''
  fi
  [ "$KIND" != - ] || KIND=''
  return 0
}

row_kind() { row_kind_set "$1"; [ -z "$KIND" ] || printf '%s\n' "$KIND"; }

# row_area <text> -> the area of a `type(area): title` line, the board row's area that session-outcomes stamps as an
# outcome row's system; nothing for a line with no well-formed prefix. lane_log logs it as the run's role.
row_area() { [ -z "$1" ] || printf '%s\n' "${1//$'\n'/ }" | notes row parse 2>/dev/null | awk -F'\t' '$2 != "" && $2 != "-" { print $2 }'; }

# workers -> one line per worker in registry order: rank, name, max tier capped at the ceiling,
# only_tag, lane, untagged. "-" stands for empty, because read collapses empty tab fields. The file with each
# live workers.<name>.max_tier setting laid over it (settings_json_overlay), as load_kinds reads kinds.json; a
# malformed override row prints nothing, so every caller's "no workers" stop names it.
workers() {
  # bounded: a numeric setting
  settings_json_overlay workers "$DISPATCH_WORKERS" | jq -r --argjson c "$UNATTENDED_TIER_CEILING" 'to_entries | to_entries[] | .key as $rank | .value
    | [$rank, .key, ([.value.max_tier // 0, $c] | min | floor),
       (.value.only_tag // "-"), (.value.lane // "-"), (.value.untagged // false)] | @tsv' 2>/dev/null
}

# re_icase <text> <ERE> -> 0 when the ERE matches the one-line text case-blind, as `grep -qiE` does, with
# no fork: bash's =~ is the same glibc regex, \b included. A board walk asked grep 8,400 times a pass (ar-4911).
re_icase() { local r on=; shopt -q nocasematch && on=1; shopt -s nocasematch; [[ $1 =~ $2 ]]; r=$?; [ -n "$on" ] || shopt -u nocasematch; return "$r"; }

# held <project> <lane> <key> <line> <dsig> -- a judged_keys line (HELD) still covers the row
held() {
  local k="$1"$'\t'"$2"$'\t'"$3"
  [ -n "${HELD["$k"$'\t'"$4"$'\t'"$5"]+x}" ] || [ -n "${HELD["$k"$'\t'"$4"$'\t*']+x}" ] || [ -n "${HELD["$k"$'\t*\t*']+x}" ]
}

# np <profile> <args...> -> notes, under that profile, or notes' own default when it is empty
# (a hand `start` may leave the profile to the CLI).
np() {
  local p="$1"
  shift
  if [ -n "$p" ]; then notes --profile "$p" "$@"; else notes "$@"; fi
}

# session_live <session> <server> [host] -- rc 1 only on evidence the tmux session is gone: tmux
# says so, or its fleet worker left the roster, so nothing could ever answer for it (reap then reads
# its PR). A worker that does not answer, or fails some other way, cannot tell, and cannot-tell is
# live: every reader counts its units and reap leaves it be. A worker session pass_room already asked is
# answered from its SESSION_SNAP, so the counts of one room ask it once. A host naming this machine is asked here.
declare -gA SESSION_SNAP=()
# PR_SNAP: the PR state lines a reap read at its start (reap_prs); settle_item alone reads them (pr_snap_line), every other reader reads live.
declare -gA PR_SNAP=()
session_live() {
  [ -n "${3:-}" ] && [ "$3" != "${FLEET_HOST:-}" ] || { tmux -L "$2" has-session -t "=$1" 2>/dev/null; return; }
  [ -z "${SESSION_SNAP["$3|$2|$1"]+x}" ] || return "${SESSION_SNAP["$3|$2|$1"]}"
  fleet_hosts >/dev/null
  fleet_host "$3" >/dev/null || return 1
  fleet_host_run "$3" tmux -L "$2" has-session -t "=$1" 2>/dev/null
  [ $? -ne 1 ]
}

# no_inherit <command> [args...] -- run it with every descriptor past stderr closed. For a child that can outlive
# this process, a tmux server above all: a server keeps the descriptors it was born with for its whole life, so one
# that `wt new` started under the start lock (fd 7; a pass also holds .lock and .beside) held that lock until it died,
# and every later start and kick waited DISPATCH_START_WAIT and failed (razer-laptop, 2026-12-05). store-sync's
# --bg fork closes its descriptors the same way. ssh needs none: it closes them itself, so a ControlPersist master
# holds no lock. Under systemd it also starts in a scope of its own: a tmux server left in the unit's cgroup dies
# with every session on it when that unit stops (razer-laptop 2026-12-07: a kick's `wt new` started the lab server
# in agentctl@fleet-dispatch-kick.service, and each kick's end killed every session on razer), and makes every human
# shell in it a machine caller (agent-panel caller). Nor does it keep a TMPDIR inside the unit's RuntimeDirectory,
# which systemd removes when that unit stops: fleet-state.service sets TMPDIR=%t/fleet-state, and the autopull pass
# its record started failed every rustc with "couldn't create a temp dir" (2026-12-08, ar-8416). <command> is an
# executable on PATH, never a function: the subshell execs it.
no_inherit() {
  (
    for f in /dev/fd/*; do f=${f##*/}; [[ "$f" =~ ^[0-9]+$ ]] && [ "$f" -gt 2 ] && eval "exec $f>&-"; done
    if [ -n "${RUNTIME_DIRECTORY:-}" ]; then
      local -a rt
      IFS=: read -ra rt <<<"$RUNTIME_DIRECTORY"
      for f in "${rt[@]}"; do
        [ -n "$f" ] || continue
        case "${TMPDIR:-}" in "$f" | "$f"/*) unset TMPDIR ;; esac
      done
      unset RUNTIME_DIRECTORY
    fi
    [ -z "${INVOCATION_ID:-}" ] || set -- systemd-run --user --scope --quiet --collect "$@"
    # This pass's bound (fleet_ssh_bound) never reaches a local server's sessions. A --host call keeps the deadline
    # its caller set: its server is the worker's, over ssh (which forwards no env), and that ssh is the call a wedged
    # worker hangs. A start sets the measured DISPATCH_START_SSH_S there, never the pass's SSH_DEADLINE (start.sh).
    case " $* " in *" --host "*) ;; *) unset FLEET_SSH_DEADLINE FLEET_SSH_WEDGED_DIR ;; esac
    exec "$@"
  )
}

# on_host <host> <command> [args...] -- run it on that fleet worker, or here when <host> is empty.
on_host() {
  local h="$1"; shift
  if [ -n "$h" ]; then fleet_host_run "$h" "$@"; else "$@"; fi
}

# claude_pid_live <session ids> -- exit 0 when a Claude process recorded for one of those ids is
# running (live_session_alive: its ~/.claude*/sessions/<pid>.json names the id, the pid is alive and not a
# zombie, and a recorded procStart matches, so a reused pid is not a session).
# agent-panel is a view of those files and can leave a live Claude out; the process is what makes a
# session gone.
claude_pid_live() {
  local -a ids
  read -ra ids <<<"$1"
  live_session_alive "${ids[@]}"
}

# park_ledger <tmux session> [<session ids>] -> the claude-acct park ledger that names the session, or one of
# its windows: its claude exited on purpose. Given the item's Claude session ids, a ledger counts only when
# its session_id is one of them (or it records none): wt recycles lanes, and a ledger nobody unparked
# otherwise covers every later item in that lane (dotfiles-agent-52's budget park of ar-5774 on 2026-11-25
# still covered ar-6522 there on 11-30, ar-7078).
park_ledger() {
  local f id
  for f in "$PARKED_DIR/$1" "$PARKED_DIR/$1":*; do
    [ -f "$f" ] || continue
    id=$(sed -n '/^session_id=/{s///p;q;}' "$f")
    if [ -z "${2:-}" ] || [ -z "$id" ] || [[ " $2 " == *" $id "* ]]; then printf '%s\n' "$f"; return 0; fi
  done
  return 1
}

# parked <tmux session> [<session ids>] -- park_ledger finds one: reap keeps the item, and it holds no
# run unit and adds no load.
parked() { park_ledger "$@" >/dev/null; }

# is_red <item json> -- the item carries the red tag.
is_red() { [[ " $(jq -r '.tags // ""' <<<"$1") " == *" red "* ]]; }

# item_tier <item json> -> the item's tier: what its title or task says (row_tier), else its `tier<N>`
# tag (fill_day stamps one), else 3 for one on a harness project
# (DISPATCH_CLEANUP_PROJECTS), else 1. The gate rides on the item, so an item a session or the human
# queued by hand (`agent-queue add`, no judge) on a harness project still gets the tier-3 gate:
# item_brief names it at start, agent-land checks it at land (`fleet-dispatch item-tier`).
item_tier() {
  local text t tags project
  text=$(jq -r '[.title // empty, .task // empty] | join("\n")' <<<"$1")
  t=$(row_tier "$text")
  tags=" $(jq -r '.tags // ""' <<<"$1") "
  project=$(jq -r '.project // ""' <<<"$1")
  if [ -z "$t" ]; then
    if [[ "$tags" =~ \ tier([1-9])\  ]]; then t=${BASH_REMATCH[1]}
    elif [[ -n "$project" && " $DISPATCH_CLEANUP_PROJECTS " == *" $project "* ]]; then t=3
    fi
  fi
  echo "${t:-1}"
}

# cmd_item_tier <slug> -- print item_tier for a queue item: agent-land's tier-3 check.
cmd_item_tier() {
  local it
  it=$(agent-queue show "${1:?item-tier: needs a slug}" --json 2>/dev/null) && [ -n "$it" ] || { say "item-tier: no queue item $1"; return 1; }
  item_tier "$it"
}

# rows <profile> <project> <lane> [all] -> "<key>\t<raw line>" for each OPEN row on the open version, or with
# `all` on every release (notes' fifth column, the version, cut). The key is the row's id, which outlives an
# edit to its text; a row with no id yet goes by its text until promote starts it, which stamps one.
rows() {
  local flag=() all=()
  [ "$3" = agent ] && flag=(--owner agent)
  [ "${4:-}" != all ] || all=(--all)
  np "$1" ptask "$2" "${flag[@]}" list "${all[@]}" 2>/dev/null | cut -f3,4 |
    sed -E 's/^[^\t]*\t(.*<!--([^>]* )?id:([a-z]{2,4}-[0-9]+)( [^>]*)?-->[[:space:]]*)$/\3\t\1/'
}

# row_line <profile> <project> <lane> <key> -> that row's raw line, nothing when it is not on the
# board. The board is read whole first: piped into something that stops early, a large board dies
# of SIGPIPE and pipefail reads the 141 as "not there". It reads every release, as fleet-triage's
# board_key_rows does: a row is found by its key wherever it is aimed. Read on the open release alone,
# triage found a watch red's row aimed at v0.3.1 and promote refused it as "not on the board as given"
# every pass, so store-sync-fresh sat 7h paged with no item (2026-12-01, ar-7282).
row_line() {
  local board
  board=$(rows "$1" "$2" "$3" all)
  K="$4" awk -F'\t' '$1 == ENVIRON["K"] { print substr($0, length($1) + 2); exit }' <<<"$board"
}

# harness_launcher <harness> -> the wrapper that runs it: its `launcher` in the map, else its own name.
harness_launcher() { jq -er --arg h "$1" '.harnesses[$h].launcher // $h' "$HARNESSES" 2>/dev/null || echo "$1"; }

# harness_profiled <harness> -> the harness name a run-type profile lists for it: itself, else its launcher (a map
# entry like lazer-reserve, launched by claude-lazer, behaves as the launcher's profile). Nothing, rc 1, when
# neither is in a profile: no profile reads such a harness.
harness_profiled() {
  local h
  for h in "$1" "$(harness_launcher "$1")"; do
    run_type_of_harness "$h" >/dev/null 2>&1 && { printf '%s\n' "$h"; return 0; }
  done
  return 1
}

# harness_source <harness> -> the source its runs spend, its `source` in the map (a row of claude-acct's
# sources file; claude-acct is the one reader of how much that source has left).
harness_source() { jq -r --arg h "$1" '.harnesses[$h].source // empty' "$HARNESSES" 2>/dev/null; }

# headless <harness> -- the harness runs to its end with no slash commands or human at the pane: its
# `headless` in the map. Codex fires the hooks in ~/.codex/hooks.json; opencode fires none.
headless() { harness_flag "$1" headless; }

# resumes <harness> -- a later run can take up an earlier run's thread: its `resume` in the map (codex,
# through agent-codex resume). A harness with no resume: true (every opencode-launcher one) stays refused plan items and --resume.
resumes() { harness_flag "$1" resume; }

# harness_flag <harness> <key> -- that key is true in the harness's map entry.
harness_flag() { jq -e --arg h "$1" --arg k "$2" '.harnesses[$h][$k] == true' "$HARNESSES" >/dev/null 2>&1; }

# is_canary <item json> -- the item is a fleet-bench canary (CANARY_JQ): it replays a merged PR and is scored fresh.
is_canary() { jq -e "$CANARY_JQ"' canary_item' <<<"$1" >/dev/null 2>&1; }

# harness_sandbox <harness> -> the lane sandbox profile its runs are held to (its `sandbox` in the map), or nothing.
harness_sandbox() { jq -r --arg h "$1" '.harnesses[$h].sandbox // empty' "$HARNESSES" 2>/dev/null; }

# item_state <slug> [item json] -> its queue state, from the json when the caller already read it (ar-9667).
item_state() {
  if [ $# -ge 2 ]; then jq -r '.state // empty' <<<"$2" 2>/dev/null; else agent-queue show "$1" --json 2>/dev/null | jq -r '.state // empty'; fi
}

# reap_item <slug> -> the item's json as reap_once's active snapshot read it (REAP_ITEM, the read its state came
# from), else as the queue has it now. reap_once fills its own; the empty global keeps a call from anywhere else on
# the fallback, where an unset name would read a slug as an arithmetic index. The per-item reads of a pass took one
# `agent-queue show` each, about 0.1 s, for every review item every pass (ar-9667).
declare -gA REAP_ITEM=()
reap_item() {
  if [ -n "${REAP_ITEM[$1]-}" ]; then printf '%s\n' "${REAP_ITEM[$1]}"; else agent-queue show "$1" --json 2>/dev/null; fi
}

# LIVE_STATES: the queue states an item is live in (live_validate, adopt.sh pr_twin_owner). VALIDATE_AFTER_JQ: the
# first validate item queued after author $a, from a slurped queue list.
LIVE_STATES='^(queued|running|review)$'
VALIDATE_AFTER_JQ='map(select(((.tags // "") | split(" ") | index("validate")) and .after == $a)) | (first // {}).slug // empty'
# live_validate <author slug> <author item json>: a live validate item of the author, printed. Its one validate:
# field names the latest filed, and a split item (two PRs) files one per PR (agent-land own_validate), so the
# field's item may be closed while the other PR's is live: any validate item after the author counts (ar-8740).
# Within a reap the candidate comes from its one read of the queue (REAP_SNAP) and a hit is confirmed live: a
# validate item a split item files mid-reap is seen on the next pass, while the validate: field is always read live.
live_validate() {
  local v; v=$(jq -r '.validate // ""' <<<"${2:-null}")
  if [ -n "$v" ] && [[ "$(item_state "$v")" =~ $LIVE_STATES ]]; then printf '%s\n' "$v"; return 0; fi
  if [ -n "${REAP_SNAP+x}" ]; then
    v=$(jq -rs --arg a "$1" "$VALIDATE_AFTER_JQ" <<<"$REAP_SNAP" 2>/dev/null)
    [ -n "$v" ] || return 0
    if [[ "$(item_state "$v")" =~ $LIVE_STATES ]]; then printf '%s\n' "$v"; return 0; fi
  fi
  active_items | jq -rs --arg a "$1" "$VALIDATE_AFTER_JQ"
}

# note_add <slug> <item json> <text> -- the item's note becomes this text, with the note it had kept
# after "; was: ", so what the session itself wrote there is not lost. Only the oldest "was:" is kept,
# so a run requeued again and again does not grow a chain.
note_add() {
  local was; was=$(jq -r '.note // ""' <<<"$2")
  [[ "$was" != *"; was: "* ]] || was=${was#*; was: }
  agent-queue set "$1" "note=$3${was:+; was: $was}" >/dev/null
}

# note_head <item json> -> the newest note note_add wrote, without the `was:` it keeps. What the last run's
# end says is here; a reader that matched the whole note read the run before as this one (ar-6900 parked on
# its first run after an ask's answer, its was: holding the requeue before the ask, ar-7078).
note_head() { local n; n=$(jq -r '.note // ""' <<<"$1"); printf '%s\n' "${n%%; was: *}"; }

# What settle_item's note says after `session <name>` when a session ended with no PR and did not close
# its item (lib/settle.sh); reconcile_epics matches it (note_head) to queue that epic's verify again.
REAP_DIED_NOTE=" ended before it closed the item"

# item_board_row <item json> -> "<profile> <project> <lane> <key>", joined by the unit separator, of an
# item with a row (agent-queue's `row`: its story, or the board row it was promoted from), else
# nothing. Not a tab: read collapses runs of tabs, so the empty profile of a default-profile row
# would shift every field after it.
# BOARD_ROW_JQ is its jq for one item with a row, shared with reap_done_rows, which reads many at once.
BOARD_ROW_JQ='.row as $r | [(.profile // ""), ($r | split(":")[0]), (.owner // "agent"), ($r | split(":")[1:] | join(":"))] | join("\u001f")'
item_board_row() { jq -r "select((.row // \"\") != \"\") | $BOARD_ROW_JQ" <<<"$1"; }

# next_items -> the queued items a pass may try, in agent-queue's order (red, urgent, sprint, the human's asks, priority, then the class mix and age),
# one JSON object a line, whatever harness each runs on: start_item routes it to a source with room.
# With --points each carries its board row's points, which a trainee reads (store item-points): every caller
# that feeds a start passes it, and a count does not, so it pays no board read.
# A failed read fails with runnable's error on stderr: a kick that hid it read every pass as "nothing queued to start" for hours.
next_items() { runnable "$@"; }
# pass_queue -- the pass's one checked read of the runnable queue (next_items --points) into NEXT_QUEUED, read again only
# once the queue changed under it: a start, a top-up, a promote or a filed trainee batch each unsets NEXT_QUEUED. rc 1 on a failed read,
# runnable's error on stderr and NEXT_QUEUED unset, so no caller reads a failed read as an empty queue.
pass_queue() {
  [ -z "${NEXT_QUEUED+x}" ] || return 0
  local q; q=$(next_items --points) || { unset NEXT_QUEUED; return 1; }
  NEXT_QUEUED=$q
}
# queued_items -> the pass's runnable queue (pass_queue), one JSON object a line; rc 1 when it cannot be read. Inside $(...) a read
# it makes is not kept, so a caller in the pass's own shell runs pass_queue first.
queued_items() { pass_queue || return 1; [ -z "$NEXT_QUEUED" ] || printf '%s\n' "$NEXT_QUEUED"; }

# lease_guard <verb> -- rc 0 on the machine that holds the fleet lease. A run pass or a kick goes through the
# gate every singleton unit has (fleet-lease fleet-dispatch), which takes the lease when it is free;
# a verb run by hand only reads it (fleet-lease held), so a hand start never moves the lease.
# Elsewhere <verb> does nothing, not even publish a pass outcome, and says why, with fleet-lease's
# rc: 1 another machine holds it, 2 this machine cannot tell (no remote answered, no holder known,
# or its store is no peer clone).
lease_guard() {
  local line rc
  if [ "$1" = run ] || [ "$1" = kick ]; then line=$(fleet-lease fleet-dispatch 2>&1); else line=$(fleet-lease held 2>&1); fi && return 0
  rc=$?
  say "$1: ${line#fleet-lease: }"
  return "$rc"
}

# reads_here -- rc 0 when this machine answers stats, starved, headroom, hosts and row-state: unless another machine holds the fleet lease
# (held rc 1), or this call is the hop from another machine (FLEET_DISPATCH_HOP). They count what the holder's
# passes wrote; this machine's copy is its last tenure's, so off the holder they read days-old numbers as
# current (the workstation, 2026-12-07, ar-7982). No holder known (rc 2) answers here, as fleet-bench's
# pipeline_record does: no machine has fresher numbers to read. row-state hops for another reason: which projects dispatch lists
# rests on this machine's checkouts (unlisted_projects), so hp-victus read 73 unowned rows of projects it never cloned
# against the holder's 1 (2026-12-11, ar-9000). It reads the holder's board copy, so a notes edit here shows once notes sync
# carries it there.
reads_here() {
  [ -z "${FLEET_DISPATCH_HOP:-}" ] || return 0
  fleet_lease_here
}

# holder_hop <verb> [args] -- run the verb on the fleet lease holder, one hop (fleet_host_run), with its rc;
# 2 and a line when `holder` names none, or this machine (its own lapsed record, as fleet_tools_host reads one);
# 2 and an `unreadable:` line when ssh to the holder fails (rc 255), naming the cause fleet_ssh_why reads
# from fleet-hosts' or ssh's own line, which goes to stderr first. A one-way worker always fails: hp-victus
# logs in to no peer (home-config ansible/inventory.yml), so its hop was a raw publickey refusal and rc 255
# (2026-12-11, after #5620). The line goes to stdout, as the verbs' own failed reads do.
# row-state then adds the last pass's count from the holder's synced KPI log (unowned_last), still rc 2: a worker
# with no ssh to the holder had no count at all (verify-ar-4364, ar-9268).
holder_hop() {
  local holder err rc=0
  if ! holder=$(fleet-lease holder 2>/dev/null) || [ -z "$holder" ] || [ "$holder" = "$FLEET_HOST" ]; then
    say "$1: no fleet lease holder known (fleet-lease status), so its numbers cannot be read" >&2
    [ "$1" != row-state ] || unowned_last
    return 2
  fi
  # Twice the deadline: the holder's own verb ends its worker calls by one (fleet_ssh_bound), so a wedged
  # worker there reads as that worker, never as the holder. Local, so fleet_host_run reads it and no caller does.
  local FLEET_SSH_DEADLINE=$(( ${FLEET_SSH_DEADLINE:-0} * 2 ))   # mechanism: derived from the verb's own bound
  # stdout passes through on fd 3; stderr is kept for fleet_ssh_why, then written out whatever the rc, so a
  # hopped verb's stderr comes after its stdout, not as it goes.
  { err=$(fleet_host_run "$holder" env FLEET_DISPATCH_HOP=1 fleet-dispatch "$@" 2>&1 1>&3 3>&-) || rc=$?; } 3>&1
  [ -z "$err" ] || printf '%s\n' "$err" >&2
  [ "$rc" = 255 ] || return "$rc"
  echo "unreadable: $1 answers on the fleet lease holder, and $(fleet_ssh_why "$holder" "$err") (rc 255)"
  [ "$1" != row-state ] || unowned_last
  return 2
}

# item_repo <project> -> the repo name its code is pushed to, the runner exporter's `repo` label
# (origin's last path segment), else its checkout's basename; nothing for a notes-only project.
item_repo() {
  local dir url
  dir=$(project_repo_path "$1"); [ -n "$dir" ] || return 0
  url=$(git -C "$dir" remote get-url origin 2>/dev/null) || url=$dir
  url=$(url_repo "$url"); url=${url##*/}   # owner/repo -> repo
  printf '%s' "${url##*:}"                 # an scp-form origin with no owner: host:repo
}

# item_headline <item json> -> its title, else the first non-blank line of its task: the one name a
# log, an event and the model-lane pick all use for the item.
item_headline() {
  jq -r '(.title // "" | select(test("\\S"))) // ([(.task // "") | split("\n")[] | select(test("\\S")) | sub("^\\s+"; "")][0] // "")' <<<"$1"
}

# item_size <item json> -> s, m or l from the `#size/` tag in its task, which promote copies from the
# board row (size_back tags the row with the judge's size, so the row's tag is the effective size);
# read by row_size_set; nothing for an unsized or `xl` item, a size model-lane does not take. The one
# read lane_pick and start's `size=` header share.
item_size() {
  local SIZE
  row_size_set "$(jq -r '.task // ""' <<<"$1")"
  case "$SIZE" in S | M | L) echo "${SIZE,,}" ;; esac
}

# item_kind <item json> -> the item's row type: its `type:` (promote copies it from the board row),
# else its title or task parsed as a row (row_kind); nothing for a bare one. The kind the session
# prompt's entry skill and the model-lane class (kind/size) share.
item_kind() {
  local k
  k=$(jq -r '.type // empty' <<<"$1"); [ -n "$k" ] || k=$(row_kind "$(jq -r '.title // .task // ""' <<<"$1")")
  [ -z "$k" ] || printf '%s\n' "$k"
}

# item_pinned <item json> -- rc 0 when the human pinned the item to a harness: an `agent:` other than
# claude (or claude-cloud, which cloud_routed reads) that no route recorded (`routed:`, start_item), so a
# requeued routed item routes again.
item_pinned() {
  jq -e '(.agent // "claude") as $a | ($a != "claude" and $a != "claude-cloud" and $a != (.routed // ""))' <<<"$1" >/dev/null 2>&1
}

# runnable [--points] -> the queued items nothing holds (agent-queue sets hold for a tag window or an unmet
# after:), one JSON object a line; --points joins each one's board row `points` (agent-queue list --points).
# An item a Claude conversation of its own still runs is left out: a requeue keeps its `sessions:`, and a pass started
# a second session on one whose first sat idle (ar-8533). cmd_start refuses one too (item_live_why), which a hand start meets.
# Each carries t, the epoch it became runnable: its queued epoch. Fails when the queue is unreadable.
# Work waits only on work that changes the same files: an item with no work in flight (no branch:, pr: or open_pr:) that names a
# repo path (LOCK_JQ named_paths) is left out while another item holds one of them (lock_holders), and of several such items naming
# one path only the first in agent-queue's order (the start order next_items keeps) is listed: one a start refuses holds its
# siblings until it starts or leaves the queue, as a day row's head does (row-state `ahead`). An item that names no path starts. A
# red (the red tag) is never held, so work that waits on its fix is never stuck behind it. Each item it leaves out is named with
# its gate once a pass (runnable_held, held_mark; ar-9880).
# Why: items that enter the queue directly (plan phases, reds, triage) skipped the fill-time rule, and 9 dispatch fixes ran at
# once on 2026-12-14 (plan plsea-look-at-all-composed-chipmunk P4). It was one change an area at a time from #5857, and one
# parked item then held its area against 11 queued items and about 72 rows (ar-10103); what two changes need apart is the files.
# A job item is no session: it takes no run unit and no pace, so start_jobs starts it and no pick or count sees it.
# RUNNABLE_JQ is that rule once, for a queued item: runnable and room_record read it.
RUNNABLE_JQ='def runnable: .hold == null and (.mode // "") != "job";'
runnable() { runnable_read kept "$@"; }
# runnable_held -> the queued items runnable leaves out, one JSON object a line, each with held: {gate, by}: gate live
# (by: its live session) or files (by: the item that holds a lock it names, and lock: that key). held_mark names each.
runnable_held() { runnable_read held; }
# runnable_read kept|held [--points] -- runnable's rule, once: kept lists what runnable lists, held the rest with why.
runnable_read() {
  local q
  local holders
  q=$(agent-queue list --json ${2:+"$2"} --state queued 2>/dev/null) || { echo "runnable: agent-queue list failed" >&2; return 1; }
  holders=$(lock_holders) || { echo "runnable: lock_holders could not read the active items" >&2; return 1; }
  # The holders go by --rawfile: an open PR's every file is a lock (ar-10415), so one 530-file PR put the list past the
  # kernel's 128 KB cap on one argv entry and every read failed with "Argument list too long" (2026-12-18).
  jq -sc --arg want "$1" --arg live " $(live_session_ids | paste -sd' ') " --rawfile holders <(printf '%s' "$holders") "$RUNNABLE_JQ$LOCK_JQ"'
    ($holders | split("\n") | map(select(length > 0) | split("\t") | {slug: .[0], key: .[1]})) as $held |
    def lock_bound: (lock_keys | length > 0) and (in_flight | not) and (.tags | words | index("red")) == null;
    def live_run: first((.sessions // "") | split(" ")[] | select(. != "") | . as $s | select($live | contains(" " + $s + " "))) // null;
    map(select(runnable))
    | reduce .[] as $i ({taken: ($held | map({key: .key, value: .slug}) | from_entries), out: [], hold: []};
        ($i | live_run) as $s
        | if $s != null then .hold += [$i + {held: {gate: "live", by: $s}}]
        elif ($i | lock_bound) then ($i | lock_keys) as $ks
          | ([$ks[] as $k | select((.taken[$k] // $i.slug) != $i.slug) | $k][0]) as $a
          | if $a != null then .hold += [$i + {held: {gate: "files", by: .taken[$a], lock: $a}}]
            else .taken += ($ks | map({key: ., value: $i.slug}) | from_entries) | .out += [$i] end
        else .out += [$i] end)
    | (if $want == "held" then .hold else .out end)[] | . + {t: (.queued | try fromdateiso8601 catch null)}' <<<"$q"
}

# usage [lines] -- the header of the fleet-dispatch script up to its second bare # line (its verbs, one a line), cut to
# the first `lines`: --help prints all of it, an error path the first 19 as before.
usage() { sed -n -e '2,3p' -e '4,/^#$/{/^#$/!p}' "$SPLIT_DIR/fleet-dispatch" | sed -n "1,${1:-999}p"; }

# The verbs that start, brief and settle steer by forge answers (so_forge_remote, so_ref_forgejo: a brief's
# checkout line, a merge's proof remote), so past the lease an unbuilt fleet-forge stops them (forge_ready, its
# message on stderr) rather than reading every Forgejo repo as GitHub.
main() {
  # Dispatch is a singleton: on any machine but the fleet lease's holder the verbs that start and
  # reap sessions stand down before they read anything.
  case "${1:-}" in
    run) run_args "${@:2}" || return $(($? == 2 ? 2 : 0)); lease_guard "$1" || return $(($? == 2)); forge_ready || return 1 ;;   # flags first (--help answers on any machine); another holder is no fault, a lease no remote can say is
    kick) lease_guard "$1" || return $(($? == 2)); forge_ready || return 1 ;;   # the kick unit and the pass share the lease, and its rcs
    reap | start | fill | promote | pull-after | route | adopt-prs) lease_guard "$1" && forge_ready || return 1 ;; stats | starved | headroom | hosts | row-state) [ "$1 ${2:-}" = "stats --room" ] || reads_here || { holder_hop "$@"; return; } ;;   # --room reads the copy the holder pushed and asks reads_here itself (room_snapshot), once: a second `fleet-lease held` here was 0.15 s of the 0.67 s a page read waited on (ar-9980)
  esac
  case "${1:-}" in
    run)
      PASS_TIMES='' PASS_MARK=$SECONDS
      shift; local room_line='' room_picks=0 room_reads=''; cmd_run "$@"; start_failed_end $?; local rc=$?; room_flush "$rc"   # the pass's last room read (room_record), once its picks are known; a failed pass held none
      local ran=$PASS_TIMES   # empty when the pass lost the lock (a NOOP) or left before the gates
      pass_mark "rest (${STARTED:-0} started)"
      # After the pass, under its lock: a canary its source holds goes back to its lane (held_return). What stays queued behind another red or the core-only policy says so (outside_mark), and what runnable holds is named on the chain log (held_mark).
      [ "$DRY" = 1 ] || ! flock -n 9 2>/dev/null || { held_return; outside_mark; held_mark; }; pass_mark holds
      [ "$DRY" = 1 ] || ! flock -n 9 2>/dev/null || exits_pass; pass_mark route   # after the starts (exits_pass)
      # A stranded PR no item names gets one, once for each probe of the watch that lists them (adopt_due).
      [ "$DRY" = 1 ] || ! flock -n 9 2>/dev/null || stage_held promote >/dev/null || ! adopt_due || cmd_adopt_prs >/dev/null || true
      pass_mark adopt
      # Past its starts: a kick may start beside the rest of this pass (beside_open).
      local past=''
      if [ "$DRY" != 1 ] && flock -n 9 2>/dev/null; then beside_reopen && past=1; fi
      # The judge after the pass, so no start waits on a model call: inside the fill alone it ran only on
      # passes that reached the board, and on 2026-11-23 a flapping k3s red and the load gate left 1,855
      # rows unjudged. A pass whose fill judged already does not judge again (judge_once). Whatever held its starts, the queue is topped up to the low water first (top_up_fill).
      [ "$DRY" = 1 ] || ! flock -n 9 2>/dev/null || stage_held promote >/dev/null || { load_pool_idle; top_up_fill; judge_once; } || true
      pass_mark judge
      # After the pass, so it counts what the pass left: stats reads this, never the gates itself.
      local held=''; [ "$DRY" = 1 ] || ! headroom_write || held=$(jq -c '.held_by // null' "$HEADROOM" 2>/dev/null)   # the pass steps line's held
      # The candidates (when its early write did not land or the judge wrote verdicts since) and hosts snapshots too, and whether its fill held (fill_held_record), only from the pass that holds
      # the lock: a skipped pass would read every board a second time beside the one running, and filled nothing.
      if [ "$DRY" != 1 ] && flock -n 9 2>/dev/null; then candidates_end_write || true; hosts_end_write || true; fill_held_record; fi
      pass_mark "headroom, candidates and hosts"
      [ -z "$past" ] || rm -f "$DIR/.beside-open"
      pass_steps_end "$ran" "$held"
      return "$rc" ;;
    kick) local room_line='' room_picks=0 room_reads='' krc; trap 'room_flush 143; exit 143' TERM; cmd_kick; krc=$?; signal_exit TERM; room_flush "$krc"; return "$krc" ;;   # as run: the round's last room read; a stopped kick (its unit's stop) writes it too, owing what fit
    candidates) load_pool_idle; OFF_SAY=1 cmd_candidates ;;
    covered) cmd_covered ;;
    suggest) shift; if [ "${1:-}" = --write ]; then candidates_write; else cmd_suggest "$@"; fi ;;
    fill) shift; cmd_fill "$@" ;;
    promote) shift; cmd_promote "$@" ;;
    pull-after) shift; cmd_pull_after "$@" ;;
    row-tries) shift; cmd_row_tries "$@" ;;
    report) cmd_report ;;
    verdicts) cmd_verdicts ;;
    route) shift; cmd_route "$@" ;;
    reap) cmd_reap ;;
    starved) starved_run ;;
    sprint-stalled) cmd_sprint_stalled ;;
    requested-stalled) cmd_requested_stalled ;; row-state) shift; cmd_row_state "$@" ;;   # one line: main() is at its shape-grow limit
    stats) shift; dispatch_stats "$@" ;;
    stopped) shift; cmd_stopped "$@" ;;
    start) shift; cmd_start "$@" ;;
    record) shift; cmd_record "$@" ;;
    restore) shift; cmd_restore "$@" ;;
    headroom) shift; cmd_headroom "$@" ;;
    item-tier) shift; cmd_item_tier "$@" ;;
    trainee-pool) shift; cmd_trainee_pool "$@" ;;
    provider-holds) cmd_provider_holds ;;
    trainee-review) shift; cmd_trainee_review "$@" ;;
    trainee-reject) shift; cmd_trainee_reject "$@" ;;
    validate) shift; cmd_validate "$@" ;;
    adopt-prs) shift; cmd_adopt_prs "$@" ;;
    rollup) shift; cmd_rollup "$@" ;;
    direct-land) shift; cmd_direct_land "$@" ;;
    hosts) shift; cmd_hosts "$@" ;;
    harness-ready) shift; cmd_harness_ready "$@" ;;
    kit) cmd_kit ;; mem) cmd_mem ;;   # one line: main() is at its shape-grow limit
    profiles) shift; cmd_profiles "$@" ;;
    lane-sandbox) shift; cmd_lane_sandbox "$@" ;;
    harness-prep) shift; harness_prep "$@" ;;
    trainee-patch) shift; cmd_trainee_patch "$@" ;;
    run-result) shift; cmd_run_result "$@" ;;
    item-end) shift; cmd_item_end "$@" ;;
    record-end) shift; cmd_record_end "$@" ;;
    canary-close) shift; cmd_canary_close "$@" ;;
    run-log) shift; cmd_run_log "$@" ;;
    backfill-end) shift; cmd_backfill_end "$@" ;;
    -h | --help) usage ;;
    *) usage 19 >&2; return 2 ;;
  esac
}
