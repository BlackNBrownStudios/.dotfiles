# shellcheck shell=bash
# fleet-dispatch lib/trainee.sh: The trainee rung: which rows a trainee may take, its floor start, batch review, patch and reject (trainee-pool, trainee-review, trainee-patch, trainee-reject), and the ladder gates a direct run shares with it (direct_why, ladder_row_why, ladder_open_why, ladder_back).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# trainee_load -- the trainee block of lanes.yaml (`model-lane trainee`) in TRAINEE_CONF, with the run log's
# ladder slugs in TRAINEE_TRIED and its per-class sample in TRAINEE_SAMPLE, each read once in this shell so the checks route() runs in subshells reuse it; {} (no trainee lane) when it cannot be read.
trainee_load() {
  # The slugs a ladder run already took (lane trainee in model-lane's run log), one read a pass: a board row
  # promoted again has a fresh queue item with no `.trainee`, so the log is the one record of the first try.
  [ -n "${TRAINEE_TRIED+x}" ] || TRAINEE_TRIED=$(jq -rR 'fromjson? | select(.lane == "trainee") | .item // empty' "$LANE_RUNS" 2>/dev/null | sort -u)
  # Each class's trainee pairs and their sample toward the promotion bar, {class: {"harness:model": [rated, landed]}},
  # which route()'s offer reads, also once a pass. A pair's runs count once per unit of work, an item's task (a run
  # with no item is its own), as model-lane's unit_stats counts them: rated is the units with an outcome, landed
  # the units with an ok one, the approved review that lands a trainee's diff (ar-10652).
  [ -n "${TRAINEE_SAMPLE+x}" ] || TRAINEE_SAMPLE=$(jq -cnR '[inputs | fromjson? | select(type == "object" and .lane == "trainee")
      | select((.class // "") != "" and (.harness // "") != "" and (.ran // "") != "" and (.outcome // "") != "")
      | {c: .class, k: "\(.harness):\(.ran)", u: (if .item then "\(.item)\u001f\(.task)" else "\u001e\(.id)" end), ok: (.outcome == "ok")}]
    | group_by(.c) | map({key: .[0].c, value: (group_by(.k)
      | map({key: .[0].k, value: [(map(.u) | unique | length), (map(select(.ok) | .u) | unique | length)]}) | from_entries)}) | from_entries' \
    "$LANE_RUNS" 2>/dev/null) || TRAINEE_SAMPLE='{}'
  [ -z "${TRAINEE_CONF:-}" ] || return 0
  TRAINEE_CONF=$(model-lane trainee 2>/dev/null) && jq -e 'type == "object"' <<<"$TRAINEE_CONF" >/dev/null 2>&1 || TRAINEE_CONF='{}'
}

# trainee_harnesses -> the trainee harnesses (lanes.yaml candidates), one a line, least recently started
# first by model-lane's run log (`store trainee-harnesses`, P215). It is the order the floor walks the board
# in, each pick taken off it before the next harness walks it. In name order nim walked before
# opencode-go every pass and took the one row a pass held, so go started nothing from 2026-11-28 to
# 12-05 with its 2 slots free (ar-7624).
trainee_harnesses() {
  trainee_load
  { cat "$LANE_RUNS" 2>/dev/null || :; } | dispatch_store trainee-harnesses --conf "$TRAINEE_CONF"
}

# item_band <item json> -> the item's size band (s, m, l, xl) in lower case: its board row's now (`size`,
# which runnable joins), else its task's #size/ tag (item_size), or nothing. A trainee reads it only when
# the row has no points: the scoring runner (inbox-size, retired) was off from 2026-11-29, so 218 of 231 rows filed
# since carry a #size/ tag alone, and the floor took none of them (ar-7427).
item_band() { local b; b=$(jq -r '.size // empty | ascii_downcase' <<<"$1"); [ -n "$b" ] && echo "$b" || item_size "$1"; }

# trainee_why <item json> [harness] -> why no trainee takes the item, rc 1, or nothing. A trainee (the
# training ladder's second rung, lanes.yaml `trainee:`) takes a row ladder_row_why lets through at the
# block's `tiers` and `tier3_share`, of at most `points`, or with no points, of a size band in its
# `sizes` (model-lane: the trial_admit.size_pts bands whose every count is within points); with a
# harness, one of its `candidates` with a ladder slot open (ladder_open_why). Its project is the
# harness's `projects` allowlist (harness_project_why), checked beside this. These tiers stand in for
# the harness's max_tier, which caps the runs no review gates (harness_tier_why). Its kind is one
# kinds.json lets a trainee take (store trainee-kind-ok): perf and ci rows need evidence the worktree
# sandbox cannot read (a host's load, a runner's CPU) or a file it cannot build (workflow yaml), and
# perf, ci and check rows landed 1 of 11 trainee tries to 2026-12-05 (ar-7625).
trainee_why() {
  local it="$1" h="${2:-}" pts max open kind
  trainee_load
  pts=$(dispatch_store item-points <<<"$it")
  [ -n "$pts" ] || jq -e --arg b "$(item_band "$it")" '$b != "" and any(.sizes[]?; . == $b)' <<<"$TRAINEE_CONF" >/dev/null ||
    { jq -r '"it carries no #pts/N" + ((.sizes // []) | if length > 0 then ", and no #size/ a trainee takes (\(join(" ")))" else "" end)' <<<"$TRAINEE_CONF"; return 1; }
  max=$(jq -r '.points // empty' <<<"$TRAINEE_CONF")
  [ -n "$max" ] || { echo "lanes.yaml has no trainee: lane (model-lane trainee)"; return 1; }
  ladder_row_why "$it" "a trainee" "$(jq -r '(.tiers // [1]) | map(tostring) | join(" ")' <<<"$TRAINEE_CONF")" \
    "$(jq -r '.tier3_share // 0' <<<"$TRAINEE_CONF")" || return 1
  kind=$(item_kind "$it")
  dispatch_store trainee-kind-ok --kinds "$DISPATCH_KINDS" -- "$kind" ||
    { echo "its kind $kind is one no trainee takes (kinds.json trainee, or human_only)"; return 1; }
  [ -z "$pts" ] || [ "$pts" -le "$max" ] || { echo "it is $pts points, and a trainee takes $max at most"; return 1; }
  trainee_public_why "$it" || return 1
  [ -n "$h" ] || return 0
  jq -e --arg h "$h" 'any(.candidates[]?; .harness == $h)' <<<"$TRAINEE_CONF" >/dev/null ||
    { echo "$h is no trainee in lanes.yaml"; return 1; }
  ladder_open_why "$h"
}

# trainee_public_why <item json> -> why a trainee may not see or do the row, rc 1, or nothing. Its
# provider is a free one, which sees the row and its repo, and its gateway sandbox builds no cargo or npm.
# So the row's repo is one of DISPATCH_TRAINEE_REPOS, its words match none of that repo's
# .githooks/sensitive-tokens.txt, and each file it names (row_paths) is tracked there, a markdown file, or
# a shell or bats file outside any cargo or npm tree; a directory, every file under it. A bare word the repo
# does not track (a jq .field, a runtime state.json) is no file the row names, so it is skipped, and so is
# one slash with no dot (and/or, /wind-down, ar-60/#3320); an untracked path with a dot or a second slash
# (scripts/gone.sh, ~/.agent/dispatch/verdicts.jsonl) is refused (ar-5747).
# A row that names no file passes: the lane sandbox (sandbox/gateway.json,
# agy.json) denies every read outside the worktree, so the work stays in the repo whatever the row
# says, and cmd_trainee_review checks the files the diff touched (trainee_diff_why). Until 2026-11-23
# such a row was refused, and the floor ran dry with 332 of them open (ar-4739).
trainee_public_why() {
  local it="$1" repo text toks tok files f manifests
  repo=$(project_repo_path "$(jq -r '.project // ""' <<<"$it")")
  [ -n "$repo" ] && [[ " $DISPATCH_TRAINEE_REPOS " == *" $repo "* ]] ||
    { echo "its repo ${repo:-(none)} is not one a trainee may see (DISPATCH_TRAINEE_REPOS)"; return 1; }
  [ -r "$repo/.githooks/sensitive-tokens.txt" ] || { echo "$repo has no .githooks/sensitive-tokens.txt to check its words by"; return 1; }
  text=$(jq -r '[.title // empty, .task // empty] | join("\n")' <<<"$it")
  ! grep -qEf <(grep -vE '^[[:space:]]*(#|$)' "$repo/.githooks/sensitive-tokens.txt") <<<"$text" ||
    { echo "its words match $repo/.githooks/sensitive-tokens.txt"; return 1; }
  toks=$(row_paths "$text" "$repo")
  manifests=$(trainee_manifests "$repo")
  while IFS= read -r tok; do
    [ -n "$tok" ] || continue
    files=$(git -C "$repo" ls-files -- "$tok" 2>/dev/null)
    [ -n "$files" ] || files=$(git -C "$repo" ls-files -- "*/$tok" 2>/dev/null)
    [ -n "$files" ] || [[ "$tok" != */* ]] || { [[ "$tok" != *.* ]] && [[ "$tok" != */*/* ]]; } ||
      { echo "it names $tok, which $repo does not track"; return 1; }
    [ -n "$files" ] || continue
    while IFS= read -r f; do
      trainee_file_ok "$repo" "$f" "$manifests" || { echo "it names $f, which is no markdown file, nor a shell or bats file outside a cargo or npm tree"; return 1; }
    done <<<"$files"
  done <<<"$toks"
}

# trainee_manifests <repo> -> the directories a Cargo.toml or package.json is tracked in, "." for the
# root, one a line: trainee_file_ok refuses any file at or under one.
trainee_manifests() {
  git -C "$1" ls-files -- 'Cargo.toml' '*/Cargo.toml' 'package.json' '*/package.json' 2>/dev/null | sed -E 's#/[^/]+$##; t; s#.*#.#'
}

# trainee_diff_why <repo> <base> -> the first file the staged diff against <base> touches that
# trainee_file_ok refuses, as a reject reason, rc 1; nothing, rc 0, when every file passes. The row's
# words no longer have to name its files (trainee_public_why), so the diff is where the sandbox's
# limit (no cargo or npm build) is held. A deleted file, or a rename's source, is judged by its path alone.
trainee_diff_why() {
  local f manifests
  manifests=$(trainee_manifests "$1")
  # --no-renames lists a rename's source too, and -z keeps a path with non-ASCII bytes unquoted.
  while IFS= read -r -d '' f; do
    [ -n "$f" ] || continue
    trainee_file_ok "$1" "$f" "$manifests" ||
      { echo "its diff touches $f, which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it"; return 1; }
  done < <(git -C "$1" diff --cached --name-only --no-renames -z "$2" 2>/dev/null)
}

# row_paths <text> <repo> -> the files and directories a row names, one a line: each word with a slash
# or a file extension (no URL, no #tag, one in brackets or quotes too, no id comment, no <placeholder> or glob, no word of digits
# and punctuation such as 0/5 or 11-20/21), and each bare word that is a .local/bin command the repo tracks.
# A leading ~/ or ./, trailing punctuation and a :line, :line-line or :line:col suffix go, so
# fleet-sessions:1751 names its file (ar-5747).
row_paths() {
  local words cmds
  words=$(sed -E 's/<!--[^>]*-->//g; s/(^|[[:space:](\[`"'"'"'])#[A-Za-z0-9_/:.-]+/\1/g' <<<"$1" | tr -s ' \t`"'"'"'(),;[]' '\n' |
    sed -E 's#^~/##; s#^\./##; s/[.:]+$//; s/(:[0-9]+(-[0-9]+)?)+$//; s#/+$##' | grep -vE '^[a-z]+://|[<>*{}$]|^[0-9/.:-]*$' | sort -u)
  cmds=$(git -C "$2" ls-files -- '.local/bin/*' 2>/dev/null | sed 's#.*/##')
  grep -E '/|\.[A-Za-z0-9]+$' <<<"$words"
  [ -z "$cmds" ] || grep -vE '/|\.[A-Za-z0-9]+$' <<<"$words" | grep -xFf <(echo "$cmds") | sed 's#^#.local/bin/#'
  return 0
}

# trainee_file_ok <repo> <file> <manifest dirs> -- rc 0 when the gateway sandbox can build what a change
# to the file needs: a .md file anywhere, since editing markdown needs no cargo or npm (the batch review
# and CI build a tree whose code embeds one); or a .sh, .bash, .zsh or .bats file, or one with no extension whose first line is
# a sh, bash or zsh shebang, in no directory a Cargo.toml or package.json sits in or above.
trainee_file_ok() {
  local d
  [[ "${2##*/}" != *.md ]] || return 0
  while IFS= read -r d; do
    [ -n "$d" ] || continue
    # "." is a manifest at the repo root: the whole tree builds with it.
    [ "$d" != . ] && [[ "$2" != "$d"/* ]] || return 1
  done <<<"$3"
  case "${2##*/}" in
    *.sh | *.bash | *.zsh | *.bats) return 0 ;;
    *.*) return 1 ;;
  esac
  # tr reads to EOF, and drops the NUL bytes of a binary's first line that a command substitution warns on
  grep -qE '^#!.*[/ ](ba|z)?sh([[:space:]]|$)' <<<"$(head -n 1 "$1/$2" 2>/dev/null | tr -d '\0')"
}

# trainee_brief <item json> -- a trainee's run: the task, done in its worktree and left there
# (`store trainee-brief`, P215), naming the trees its edits stay out of (trainee_manifests).
trainee_brief() {
  local trees
  trees=$(trainee_manifests "$(project_repo_path "$(jq -r '.project // ""' <<<"$1")")" | paste -sd, | sed 's/,/, /g')
  dispatch_store trainee-brief --trees "$trees" <<<"$1"
}

# linked_base -> HEAD of the linked worktree this runs in, rc 1 in a main checkout or none: a ladder
# tail resets its worktree to that base, which in a main checkout would discard work.
linked_base() {
  local b
  b=$(git rev-parse HEAD 2>/dev/null) && is_linked_checkout . && echo "$b"
}

# cmd_trainee_review <slug> -- the tail of a trainee's run (gateway_launch), outside its sandbox, in its
# worktree. The diff it left becomes TRAINEE_DIR/<slug>.patch beside its base (<slug>.base), the
# worktree goes back to that base so wt reaps it, and the row waits in review, where reap leaves an
# item with a note, for the next batch review (trainee_batch_start). No diff, or no reviewer lane
# (lanes.yaml trainee:), is a reject (cmd_trainee_reject).
cmd_trainee_review() {
  local slug="${1:?trainee-review: needs a slug}" it trn base patch why nodiff end
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || { say "trainee-review: no queue item $slug"; return 1; }
  trn=$(jq -r '.trainee // empty' <<<"$it")
  [ -n "$trn" ] || { say "trainee-review: no trainee ran $slug"; return 2; }
  [ "$(jq -r .state <<<"$it")" = running ] || { say "trainee-review: $slug is $(jq -r .state <<<"$it"), not running"; return 2; }
  # The reset below discards what the diff saved, so it runs only in a linked worktree, never a main checkout.
  base=$(linked_base) || { say "trainee-review: $PWD is no linked worktree"; return 1; }
  # The marker is read and removed before the diff is saved, so it never counts as the run's diff.
  nodiff=$(dispatch_store no-diff-kind .no-diff)
  mkdir -p "$TRAINEE_DIR" || { say "trainee-review: no $TRAINEE_DIR"; return 1; }
  patch="$TRAINEE_DIR/$slug.patch"
  git add -A && git diff --cached --binary "$base" >"$patch" && echo "$base" >"$TRAINEE_DIR/$slug.base" ||
    { say "trainee-review: could not save the diff $trn left on $slug"; return 1; }
  if [ ! -s "$patch" ]; then
    case "$nodiff" in
      already-fixed | blocked) cmd_trainee_reject "$slug" --cause "$nodiff" --why "$(trainee_empty_why "$it" "$trn" "$nodiff")" ;;
      *) end=$(trainee_end "$it"); run_types_ok || return 1
         # A run that ended outside the model is queued again unrated, never filed as the trainee's redo.
         if run_type_item_outside_end "$it" "$end"; then cmd_trainee_reject "$slug" --end "$end" --why "$(trainee_empty_why "$it" "$trn" "$nodiff" "$end")"
         else cmd_trainee_reject "$slug" --why "$(trainee_empty_why "$it" "$trn" "$nodiff" "$end")"; fi ;;
    esac
    return
  fi
  why=$(trainee_diff_why "$(git rev-parse --show-toplevel)" "$base") ||
    { cmd_trainee_reject "$slug" --why "$why" || return  # still running: the worktree keeps the diff
      git reset -q --hard "$base" && git clean -fdq || say "trainee-review: could not put $PWD back at $base, so wt reap leaves it"
      return 0; }
  # The worktree goes back to its base only once the row waits in review: until then it holds the diff too.
  trainee_load
  if [ -z "$(jq -r '.reviewer_model // empty' <<<"$TRAINEE_CONF")" ]; then
    cmd_trainee_reject "$slug" --why "lanes.yaml names no trainee reviewer" || return
  else
    agent-queue set "$slug" "note=trainee $trn left a diff; the next trainee batch review lands it or sends the row back" >/dev/null &&
      agent-queue move "$slug" review >/dev/null ||
      { say "trainee-review: could not move $slug to review; it stays running, its diff in $patch and in $PWD"; return 1; }
    say "trainee-review: $slug's diff is $patch; it waits for the next batch review"
  fi
  git reset -q --hard "$base" && git clean -fdq || say "trainee-review: could not put $PWD back at $base, so wt reap leaves it"
}

# trainee_end <item json> -> why the trainee's session ended (item_end), read where the run ran: the review runs there, so the
# item's host is dropped and its record is read here.
trainee_end() { item_end "$(jq -c 'del(.host)' <<<"$1")"; }

# trainee_empty_why <item json> <trainee> [already-fixed|blocked|other] [end] -> the reject reason for a run that left no diff: what ended its
# session (item_end) when that was not the model finishing its turn, else that it stopped with no diff and no .no-diff it could read, with the end it
# had (stopped, or "not found": no record here). The review runs where the run ran, so the item's host is dropped. ar-4265's counts are in PR #3989;
# the rollup trainee op counts "stopped with no diff and" as one cause. A turn ended on a test still running is the model's miss, rated as one.
trainee_empty_why() {
  local end
  case "${3:-}" in
    already-fixed) echo "$2 found the task already fixed in the code (already-fixed), with no diff"; return ;;
    blocked) echo "$2 could not do the task without a human decision or access it lacks (blocked), with no diff"; return ;;
  esac
  end=${4-$(trainee_end "$1")}
  case "$end" in
    provider) echo "$2's session ended on a provider refusal or error (end provider: a rate limit, budget or provider fault), with no diff" ;;
    refused) echo "$2's session ended on the provider refusing its key (end refused), with no diff" ;;
    limit) echo "$2's session ended on a usage limit (end limit), with no diff" ;;
    timeout) echo "$2's session ran out its harness timeout (end timeout), with no diff" ;;
    cut) echo "$2's session was cut off mid-work (end cut), with no diff" ;;
    *) echo "$2 stopped with no diff and $([ "${3:-}" = other ] && echo 'a .no-diff the review cannot read: its first word is neither already-fixed nor blocked' || echo 'no .no-diff marker') (session end: ${end:-not found})" ;;
  esac
}

# trainee_waiting -> the rows whose diff waits for a batch review, as item JSON lines: in review, a
# trainee's, their patch in TRAINEE_DIR, and no PR yet (an approved row whose PR has not merged is no
# new diff). A run on a fleet worker left its patch in the worker's TRAINEE_DIR, so it is fetched here
# first (trainee_fetch).
trainee_waiting() {
  active_items | jq -c 'select(.state == "review" and (.trainee // "") != "" and ((.pr // "") == ""))' |
    while IFS= read -r it; do
      [ -s "$TRAINEE_DIR/$(jq -r .slug <<<"$it").patch" ] || trainee_fetch "$it" || continue
      echo "$it"
    done
  return 0
}

# trainee_title <text> -> a title as trainee_landed compares it: lower case, with no <!-- --> comment, #tags,
# leading type(scope): or trailing (ar-N) and (#N) asides.
trainee_title() {
  sed -E -e 's/<!--.*-->//g; s/(^|[[:space:]])#[^[:space:]]+//g; s/^[[:space:]]*[A-Za-z]+(\([^)]*\))?!?:[[:space:]]*//' \
    -e ':a' -e 's/[[:space:]]*\((#[0-9]+|[A-Za-z]+-[0-9]+)\)[[:space:]]*$//' -e 'ta' -e 's/[[:space:]]+/ /g; s/^ //; s/[ .]*$//' <<<"$1" | tr '[:upper:]' '[:lower:]'
}

# trainee_landed <item json> -> owner/repo#N, the squash-merged PR on its project's origin/main since the
# trainee's base (TRAINEE_DIR/<slug>.base) whose subject is the row's title (trainee_title); rc 1 for none, a
# title of under TRAINEE_LANDED_WORDS words, or a base or repo it cannot read. A short title ("bump deps") is
# shared by unrelated PRs, and a PR naming the slug may be one phase of several, so neither is the proof. The fix of a row filed twice, or
# landed under another item, records no PR on it, so the row sat in review until a batch review found it
# by hand: ar-8238 by #5137 and ar-8240 by #5158, 3 days (ar-9100). It reads origin/main as fetched
# (trainee_drop_landed fetches it).
TRAINEE_LANDED_WORDS=5   # mechanism: the real twins (ar-8238, ar-8240) run 10 words and more
trainee_landed() {
  local slug dir base repo title subj
  slug=$(jq -r .slug <<<"$1")
  dir=$(project_repo_path "$(jq -r '.project // ""' <<<"$1")"); [ -n "$dir" ] && [ -d "$dir" ] || return 1
  base=$(head -n 1 "$TRAINEE_DIR/$slug.base" 2>/dev/null); [ -n "$base" ] || return 1
  title=$(trainee_title "$(item_headline "$1")"); [ "$(wc -w <<<"$title")" -ge "$TRAINEE_LANDED_WORDS" ] || return 1
  repo=$(url_repo "$(git -C "$dir" remote get-url origin 2>/dev/null)"); [[ "$repo" == */* ]] || return 1
  git -C "$dir" cat-file -e "$base^{commit}" 2>/dev/null || return 1
  while IFS= read -r subj; do
    [[ "$subj" =~ \(#([0-9]+)\)$ ]] && [ "$(trainee_title "$subj")" = "$title" ] || continue
    echo "$repo#${BASH_REMATCH[1]}"; return 0
  done < <(git -C "$dir" log --format=%s "$base..origin/main" 2>/dev/null)
  return 1
}

# trainee_drop_landed <item json lines> -- drop each waiting row whose fix is already on main (trainee_landed)
# with agent-queue drop --done-by, so its row closes as done; its trainee run is filed unrated (already-fixed:
# a diff that duplicates main is no reject) and its patch goes. A drop that fails leaves the row waiting, logged.
# Rc 0 when it dropped one, so the caller reads the waiting rows again. Each project's origin is fetched once,
# bounded by FLEET_FETCH_SECS, and not on a dry run.
trainee_drop_landed() {
  local it slug pr run why err dir dropped=1
  while IFS= read -r dir; do
    [ -n "$dir" ] && [ "$DRY" != 1 ] || continue
    GIT_TERMINAL_PROMPT=0 timeout "$FLEET_FETCH_SECS" git -C "$dir" fetch -q origin main </dev/null 2>/dev/null ||
      logline "trainee floor: could not fetch origin main in $dir; its rows are read against origin/main as last fetched"
  done < <(jq -r '.project // empty' <<<"$1" | sort -u | while IFS= read -r p; do project_repo_path "$p"; echo; done)
  # The rows on fd 3, so a command in the loop that reads stdin cannot eat the next one.
  while IFS= read -r -u 3 it; do
    [ -n "$it" ] || continue
    pr=$(trainee_landed "$it") || continue
    slug=$(jq -r .slug <<<"$it")
    why="its fix landed on main by $pr after trainee $(jq -r .trainee <<<"$it")'s base, so its diff duplicates main"
    if [ "$DRY" = 1 ]; then say "trainee floor: would drop $slug: $why"; continue; fi
    if ! err=$(agent-queue drop "$slug" --done-by "$pr" --why "$why" 2>&1); then
      err="$pr looks like its fix, but agent-queue drop refused it: ${err//$'\n'/; }"
      say "trainee floor: $slug still waits for review: $err"; logline "trainee floor: $slug still waits for review: $err"; continue
    fi
    run=$(jq -r '.lane_run // empty' <<<"$it")
    [ -z "$run" ] || trainee_run_outcome "$run" "$it" unrated --why "$why" --cause already-fixed ||
      logline "model-lane outcome $run unrated failed; $slug's drop reason is on its item only"
    rm -f "$TRAINEE_DIR/$slug.patch" "$TRAINEE_DIR/$slug.base"
    say "trainee floor: dropped $slug: $why"; logline "trainee floor: dropped $slug: $why"
    dropped=0
  done 3<<<"$1"
  return "$dropped"
}

# trainee_fetch <item json> -- copy the patch and base a trainee run on the item's fleet worker (host:)
# left in that worker's TRAINEE_DIR into this one's; rc 1, the files untouched, when it ran here, the
# worker does not answer, or it holds no patch.
trainee_fetch() {
  local host slug tmp
  IFS=$'\t' read -r host slug < <(jq -r '[.host // "", .slug] | @tsv' <<<"$1")
  [ -n "$host" ] && [ "$host" != "${FLEET_HOST:-}" ] || return 1
  mkdir -p "$TRAINEE_DIR" || return 1
  tmp="$TRAINEE_DIR/$slug.fetch.$$"
  fleet_host_run "$host" fleet-dispatch trainee-patch "$slug" >"$tmp" 2>/dev/null && [ -s "$tmp" ] &&
    tail -n +2 "$tmp" >"$tmp.patch" && [ -s "$tmp.patch" ] && head -n 1 "$tmp" >"$TRAINEE_DIR/$slug.base" &&
    mv -f "$tmp.patch" "$TRAINEE_DIR/$slug.patch" || { rm -f "$tmp" "$tmp.patch"; return 1; }
  rm -f "$tmp"
  logline "trainee: fetched $slug's patch from $host"
}

# cmd_trainee_patch <slug> -- this machine's base for that row's trainee diff, one line, then the patch
# (TRAINEE_DIR); rc 1, nothing printed, with no patch. A dispatcher runs it on the worker (trainee_fetch).
cmd_trainee_patch() {
  [[ "${1:-}" =~ ^[A-Za-z0-9._-]+$ ]] || { say "trainee-patch: no slug"; return 2; }
  [ -s "$TRAINEE_DIR/$1.patch" ] && [ -s "$TRAINEE_DIR/$1.base" ] || return 1
  head -n 1 "$TRAINEE_DIR/$1.base" && cat "$TRAINEE_DIR/$1.patch"
}

# trainee_review_task <item json> <trainee> <base> <patch> <task key> -> one row's part of a batch
# review's brief (trainee_batch_task).
trainee_review_task() {
  local slug repo t3=''
  slug=$(jq -r .slug <<<"$1")
  repo=$(project_repo_path "$(jq -r '.project // ""' <<<"$1")")
  # A tier-3 row lands behind agent-land's review_gate, so its review says so up front.
  [ "$(item_tier "$1")" != 3 ] || t3=" This row is tier 3: before landing, run /code-review high on the PR, fix or answer each finding, and add the PR body line \"Review: /code-review high, <what it found and what you did>\", which agent-land requires."
  cat <<EOF
## Queue item $slug

The trainee $2 ran this row in a sandbox, on base $3 of ${repo:-its project repo}, and could not commit. Its whole change is the patch $4.$t3

The row it was given:
$(jq -r .task <<<"$1")

- Approve: cut a worktree of ${repo:-the repo} off origin/main, \`git apply --3way $4\`, make the small fixes, and take it to landed by the one-shot skill from its step 3a (final-pass, validate, PR, land). The PR body carries the lines "Item: $slug"${5:+, "Task: $5"} and "Trainee: $2, approved by review". Before landing, record what you changed: \`agent-queue set $slug review_fix=none\` when the patch landed as it was, \`review_fix=small\` when you fixed or added something on top. Land with \`agent-land <N> --item $slug\`.
- Reject: \`fleet-dispatch trainee-reject $slug --why "<one line: what was wrong>"\`. The row goes back to the normal queue, on claude.
EOF
}

# trainee_batch_task <batch slug> <item json lines> -> a batch review item's whole brief (item_brief
# passes it as it stands): one part a waiting row, made when the batch is filed and started.
trainee_batch_task() {
  local it trn
  cat <<EOF
This is agent-queue item $1. Review each diff the trainees left below, one at a time, and land it or send its row back: one PR per approved row.

Approve only when the diff does the row correctly and fully and needs at most small fixes; anything more is a reject, so the trainee's record stays true. When every row below is landed or sent back, \`agent-queue move $1 done --status ok --why "<what you reviewed>, no PR of its own"\`.
EOF
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    trn=$(jq -r .trainee <<<"$it")
    echo
    trainee_review_task "$it" "$trn" "$(cat "$TRAINEE_DIR/$(jq -r .slug <<<"$it").base" 2>/dev/null || echo unknown)" \
      "$TRAINEE_DIR/$(jq -r .slug <<<"$it").patch" "$(cut -d$'\x1f' -f4 <<<"$(item_board_row "$it")")"
  done <<<"$2"
}

# trainee_batch_headless <batch slug> -> what a batch review on a headless harness (the reviewer_fallback,
# trainee_reviewer_pin) adds to its brief: no slash commands, so the one-shot skill is read, and a tier-3
# row stops at its open PR, since agent-land's review_gate wants the Review line /code-review high writes.
# own_parked_pr gives that green PR a claude lander, as it does any headless tier-3 run's (item_brief --pr-only).
trainee_batch_headless() {
  cat <<EOF

You run headless: no slash commands and no human at the pane. Where a row says to take it to landed by the one-shot skill, read ~/.claude/skills/one-shot/SKILL.md and follow it from step 3a. A tier-3 row cannot land from here: agent-land wants the Review line that /code-review high writes, which you cannot run, and you never write that line yourself. Approve one as far as its open PR (the one-shot skill's --pr-only), then \`agent-queue set <slug> review_fix=<none|small> pr=<owner>/<repo>#<N>\` and leave its item in review: once its checks are green, dispatch starts a Claude lander that reviews and lands it. A row at its open PR counts as done for this batch, so close $1 as above once each row is landed, at its open PR, or sent back.
EOF
}

# trainee_run_outcome <run> <item json> <outcome> [model-lane outcome args] -- file the outcome on the trainee's model-lane
# run. The item can name a run (lane_run) that model-lane's log lacks: 8 items of 12-16..12-18 do (ar-10328:
# ar-10305's 5fed2195, in no host's runs.jsonl and no commit of its git history), and every `model-lane outcome` on
# one, this and the requeue's own in agent-queue move, fails "no run". The item is the evidence the run happened
# (its `trainee:` pair, its lane_run), so a run model-lane answers "no run" for is logged again under its id (lane
# trainee, class kind/size when the item has both) and the outcome filed on that, for a redo or failed outcome only (an
# unrated one needs no run to count); the log line names the lost id. Any other failure fails.
trainee_run_outcome() {
  local run=$1 it=$2 err slug h m cls
  shift 2
  err=$(model-lane outcome "$run" "$@" 2>&1 >/dev/null) && return 0
  [[ $err == *"no run $run"* && ( $1 == redo || $1 == failed ) ]] || return 1
  IFS='|' read -r slug h m cls < <(jq -r '[.slug, (.trainee // ":" | split(":")[0]), (.trainee // ":" | sub("^[^:]*:"; "")), (if .type and .size then "\(.type)/\(.size)" else "" end)] | join("|")' <<<"$it")
  [ -n "$h" ] && [ -n "$m" ] || return 1
  logline "model-lane has no run $run for $slug; logging it again as trainee $h:$m, then filing the outcome"
  model-lane log --id "$run" --item "$slug" --task "$(item_headline "$it")" --lane trainee --by rule --picked "$m" --ran "$m" --harness "$h" ${cls:+--class "$cls"} >/dev/null 2>&1 &&
    model-lane outcome "$run" "$@" >/dev/null 2>&1
}

# cmd_trainee_reject <slug> [--cause <c>] --why <text> -- the row goes back to the normal queue on claude
# (its outcome a redo on the trainee's run, ladder_back), with the reason as its note; its `trainee:`
# stays, so no trainee takes it again (trainee_why). --cause is the requeue's cause (MOVE_CAUSES, reject
# when absent); an UNRATED_CAUSES one (already-fixed, blocked: a no-diff run that says why) files the run
# unrated, so it is no reject for first-attempt approval or the rollup. --end <reason> (the trainee profile's outside_ends) is a run that
# ended outside the model (a provider fault, a refusal, a limit, a cut, a timeout): recorded on the item, its run
# filed unrated with that end as the cause, never a redo.
cmd_trainee_reject() {
  local slug="${1:?trainee-reject: needs a slug}" why='' it trn run ty cause=reject o=redo end='' back=''
  shift
  local given=''
  while [ "${1:-}" = --cause ] || [ "${1:-}" = --end ]; do
    if [ "$1" = --cause ]; then cause=${2:-}; given=1; else end=${2:-}; fi
    shift 2 || true
  done
  [ "${1:-}" = --why ] && [ -n "${2:-}" ] || { say "trainee-reject: needs --why \"<one line>\""; return 2; }
  if [ -n "$end" ]; then
    # A run that ended outside the model: no reject of it, so its outcome is unrated with the end as its cause.
    [ -z "$given" ] || { say "trainee-reject: --end and --cause name the same thing: give one"; return 2; }
    ty=$(run_type_by_judge trainee-review) || return
    run_type_outside_end "$ty" "$end" || { say "trainee-reject: --end is one of $(run_type_get "$ty" outside_ends | jq -r 'join(" ")'), not $end"; return 2; }
    cause=$end o=unrated
  else
    case " $MOVE_CAUSES " in *" $cause "*) ;; *) say "trainee-reject: --cause is one of $MOVE_CAUSES, not $cause"; return 2 ;; esac
  fi
  ! unrated_cause "$cause" || o=unrated
  back=$cause
  ! unrated_end "$end" || back=   # the move files an UNRATED_ENDS end unrated by itself, and takes no cause for it
  why=$2
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || { say "trainee-reject: no queue item $slug"; return 1; }
  trn=$(jq -r '.trainee // empty' <<<"$it")
  [ -n "$trn" ] || { say "trainee-reject: no trainee ran $slug"; return 2; }
  # The why goes on the trainee's run, the reject reason `model-lane score` prints per pair; the requeue
  # below files the same redo again, which model-lane checks no bar for twice.
  run=$(jq -r '.lane_run // empty' <<<"$it")
  [ -z "$run" ] || trainee_run_outcome "$run" "$it" "$o" --why "$why" --cause "$cause" || logline "model-lane outcome $run $o failed; $slug's reject reason is in its note only"
  ladder_back "$slug" "trainee $trn rejected: $why" "$back" "$end" || { say "trainee-reject: could not send $slug back to the queue"; return 1; }
  rm -f "$TRAINEE_DIR/$slug.patch" "$TRAINEE_DIR/$slug.base"
  say "trainee-reject: $slug is back in the queue, on claude: $why"
}

# trainee_floor_why -> FLOOR_WHY, why the trainee floor is shut now (no trainee: lane, else floor_gate's
# answer on the trainee's own resources, TRAINEE_GATE=1: the agent-hold, the gateway and the
# GitHub budget; no Claude account, no load here), empty when it may start; trainee-pool reads it too,
# so the readout and the pass say one thing.
trainee_floor_why() {
  trainee_load
  jq -e '[.candidates[]?.harness] | length > 0' <<<"$TRAINEE_CONF" >/dev/null 2>&1 ||
    { FLOOR_WHY="lanes.yaml has no trainee: lane (model-lane trainee)"; return 0; }
  TRAINEE_GATE=1 floor_gate
}

# trainee_floor_log <why> [<cause>] -- a line on why the trainee floor started no trainee run, or none on some harness, or
# what the batch review did or why it was not filed: said, and written to the journal (logline) except on a dry run. The
# cause, <why> when not given, goes to TRAINEE_FLOOR_LOG (trainee_floor_record): give one without the load, age or slug a
# pass changes, so a steady cause is one line a day; an empty one records nothing (a batch filed is no floor cause). Said
# alone, the lines of 2026-12-02 (0 trainee runs) and 12-06 were lost (ar-8512), and 12-14 to 12-15 held every trainee at
# max_waiting with no batch filed and no journal line on why (ar-10581).
trainee_floor_log() { say "trainee floor: $1"; [ "$DRY" = 1 ] || { logline "trainee floor: $1"; [ -z "${2-$1}" ] || trainee_floor_record "${2-$1}"; }; }

# trainee_floor_record <why> -- a {ts, host, why} line in TRAINEE_FLOOR_LOG unless this host recorded the same why this UTC
# day, so a steady cause is one line a day, not one a pass, even when a pass logs two causes in turn; lines older than
# TRAINEE_FLOOR_KEEP_DAYS go. The journal holds only the lease holder's lines and rolls: 12-06 and 12-10 landed no trainee
# run and no journal kept why, while this file syncs with the store and the scorecard reads each day's causes (ar-10582).
trainee_floor_record() {
  local now host=${FLEET_HOST:-$(hostname)} line
  now=$(date -u +%FT%TZ)
  jq -enR --arg h "$host" --arg d "${now%%T*}" --arg w "$1" \
    'any(inputs | fromjson? | objects; .host == $h and (.ts // "")[0:10] == $d and .why == $w)' \
    "$TRAINEE_FLOOR_LOG" >/dev/null 2>&1 && return 0
  line=$(jq -cn --arg ts "$now" --arg h "$host" --arg w "$1" '{ts: $ts, host: $h, why: $w}') || return 0
  { jq -cR --arg c "$(date -u -d "-$TRAINEE_FLOOR_KEEP_DAYS days" +%F)" 'fromjson? | objects | select((.ts // "")[0:10] >= $c)' "$TRAINEE_FLOOR_LOG" 2>/dev/null
    printf '%s\n' "$line"; } > "$TRAINEE_FLOOR_LOG.$$" && mv -f "$TRAINEE_FLOOR_LOG.$$" "$TRAINEE_FLOOR_LOG" || rm -f "$TRAINEE_FLOOR_LOG.$$"
}

# trainee_floor_start -- keep the trainee slots busy (each source's room, lanes.yaml max_waiting) past the
# pace target: the free keys sat at 0% on 11-18 while every pass ran over it. First the owner of a
# trainee's PR (trainee_land_start), else the batch review (trainee_batch_start), one trainee review
# live at a time, then one start a pass on each trainee harness with a slot, least recently run first (trainee_harnesses): the first queued
# row it takes (trainee_queued_pick), else the top-ranked board row it takes (trainee_board_pick),
# promoted and started in the same step, so no promoted row waits in the queue. The gate still holds
# it, route still needs the trainee's source room, and each pass says why the floor is shut when it
# is (trainee_floor_log): a silent starved floor goes unseen. Rc FLOOR_SHUT when nothing started.
# Off with lanes.yaml trainee `candidates: []`.
trainee_floor_start() {
  local before=${STARTED:-0} why h hs=() shut=() dry=() queued board='' bread=0 bfail=0 it c key rc cwhy='' cwait="this machine's pace" slots="the trainee slots still fill"
  trainee_load
  mapfile -t hs < <(trainee_harnesses)
  trainee_floor_why; why=$FLOOR_WHY
  # No trainee lane (candidates: []) is the floor's off switch: nothing of it starts, claude's part included.
  [ "${#hs[@]}" -gt 0 ] || { rm -f "$TRAINEE_DRY"; trainee_floor_log "shut, $why"; return "$FLOOR_SHUT"; }
  # The batch review and a trainee PR's owner run on claude under claude's own gates (hold, restore walk, github budget,
  # this machine's pace, readable account usage), never FLOOR_WHY's gateway or cluster gate (ar-10580). With no account
  # room the owner waits in route and the batch review goes to reviewer_fallback (trainee_reviewer_pin).
  [ -z "$why" ] || { slots="the trainee floor is shut"; cwhy=$(TRAINEE_GATE=1 gate); [ -z "$cwhy" ] || cwait=$cwhy; }; cwhy=${cwhy:-$(machine_here_why)}
  [ -n "$cwhy" ] || { cwhy=$(acct_room; [ $? = 2 ] && printf 'account usage unreadable (%s)' "$ACCT_WHY"); cwait="unreadable account usage"; }
  if [ -n "$cwhy" ]; then rc=$FLOOR_SHUT
    [ -z "$(trainee_waiting)$(trainee_land_items)" ] || trainee_floor_log "the batch review and a trainee PR's owner (claude) wait: $cwhy; $slots" "the batch review and a trainee PR's owner (claude) wait on $cwait"
  else
    trainee_land_start; rc=$?
    case "$rc" in 0 | "$FLOOR_SHUT") ;; *) trainee_floor_log "a trainee PR's owner did not start (rc $rc); $slots" ;; esac
    trainee_batch_start; rc=$?
  fi
  # A batch that could not be filed or started is logged, never the end of the pass (the queue may be locked).
  case "$rc" in 0 | "$FLOOR_SHUT") ;; *) trainee_floor_log "the batch review did not file or start (rc $rc); $slots" ;; esac
  # A shut floor is no dry pool: its hold or gate is what starved and the Stopped line name.
  [ -z "$why" ] || { rm -f "$TRAINEE_DRY"; trainee_floor_log "shut, $why"; [ "${STARTED:-0}" -gt "$before" ] || return "$FLOOR_SHUT"; return 0; }   # mechanism: an unset STARTED is no start yet
  pass_queue && queued=$NEXT_QUEUED || { trainee_floor_log "the queue's runnable items could not be read"; settle FAILED "trainee floor: the queue's runnable items could not be read"; return 1; }
  local nb refused; refused=$(scratch_mktemp) || return 1
  for h in "${hs[@]}"; do
    why=$(trainee_pass_why "$h") || { shut+=("$why"); continue; }
    it=$(trainee_queued_pick "$h" "$queued")
    if [ -z "$it" ]; then
      [ "$bread" = 1 ] || { board=$(trainee_rows) || { trainee_floor_log "the board read failed"; bfail=1; }; bread=1; }
      : >"$refused"
      c=$(trainee_board_pick "$h" "$board" "$refused")
      if [ -s "$refused" ]; then
        # a failed filter keeps the board as read: an empty one would mark every later harness dry
        if nb=$(jq -c --rawfile r "$refused" '($r | split("\n") | map(select(. != "") | {(.): true}) | add // {}) as $x
          | select($x[(.project // "") + "\t" + (.key // "")] | not)' <<<"$board"); then board=$nb
        else say "trainee floor: the refused-row filter failed; the board stays as read"; fi
      fi
      [ -n "$c" ] || { shut+=("$h has a slot, and no queued or board row is one it takes"); dry+=("$h"); continue; }
      key=$(jq -r .key <<<"$c")
      board=$(jq -c --arg k "$key" --arg p "$(jq -r .project <<<"$c")" 'select(.key != $k or .project != $p)' <<<"$board")
      if [ "$DRY" = 1 ]; then say "trainee floor: would promote $(jq -r .project <<<"$c") row $key and start it on $h"; continue; fi
      PROMOTED=''
      promote "$c" "$(jq -r '[if .cleanup == 0 then "cleanup" else empty end, if .tier then "tier\(.tier)" else empty end] | join(" ")' <<<"$c")" \
        "$(row_task "$c")" >/dev/null && [ -n "$PROMOTED" ] || { shut+=("$h: could not promote row $key"); continue; }
      it=$(agent-queue show "$PROMOTED" --json --points)
      say "trainee floor: promoted row $key to queue item $PROMOTED for $h"
    fi
    trainee_start_one "$h" "$it" || { rc=$?; rm -f "$refused"; return "$rc"; }
    queued=$(jq -c --arg s "$(jq -r .slug <<<"$it")" 'select(.slug != $s)' <<<"$queued")
  done
  rm -f "$refused"
  [ "${#shut[@]}" -eq 0 ] || { why=$(printf '%s; ' "${shut[@]}"); trainee_floor_log "${why%; }"; }
  # Each harness with a slot and no row it takes is dry since the first pass that found it so, one line
  # a harness; a harness that started or was shut for another reason drops its line. starved reads the
  # ages. A failed board read says nothing about the pool, so it leaves the marks as they were. On
  # 2026-11-23 it ran dry at 06:21 with free slots on go and ocfree, and nothing said so (ar-4739).
  [ "$DRY" = 1 ] || [ "$bfail" = 1 ] || trainee_dry_mark "${dry[@]}"
  [ "${STARTED:-0}" -gt "$before" ] || return "$FLOOR_SHUT"
}

# trainee_start_one <harness> <item json> -- start the harness's pick (start_items); a pick that did not start adds
# why to the caller's shut list, which start_items said on stdout alone. Rc start_items', its floor line written
# first when that ends the pass.
trainee_start_one() {
  local t_slug t_sb=${STARTED:-0} t_nr=${#NO_ROUTE[@]} t_sf=${START_FAILED:-} rc why   # mechanism: no start counted yet is none
  local PICK_WHY=''   # this start's own pick_item sets it; an earlier pick's why is not this pick's
  t_slug=$(jq -r .slug <<<"$2")
  TRAINEE_PASS=1 TRAINEE_HARNESS=$1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$2" 1; rc=$?
  [ "$rc" = 0 ] || { trainee_floor_log "$1: the start of $t_slug ended the pass (rc $rc)"; return "$rc"; }
  [ "${STARTED:-0}" -eq "$t_sb" ] && [ "$DRY" != 1 ] || return 0   # mechanism: no start counted yet is none
  if [ "${#NO_ROUTE[@]}" -gt "$t_nr" ]; then why="no source with room: ${ROUTE_WHY:-${NO_ROUTE[-1]}}"
  elif [ "${START_FAILED:-}" != "$t_sf" ]; then why=${START_FAILED_WHY:-its launch failed}
  elif [ -n "${PICK_WHY:-}" ]; then why=$PICK_WHY
  else why="its start went no further (another start took it, its project is hidden here, or account usage is unreadable)"; fi
  shut+=("$1: $t_slug did not start, $why")
}

# trainee_dry_mark <harness>... -- TRAINEE_DRY holds one "<harness> TAB <epoch>" line for each harness
# named: its old epoch when it was dry already, else now. Every other harness's line goes, and with
# none named the file goes.
trainee_dry_mark() {
  local h since out=''
  [ "$#" -gt 0 ] || { rm -f "$TRAINEE_DRY"; return 0; }
  for h in "$@"; do
    since=$(awk -F'\t' -v h="$h" '$1 == h && $2 ~ /^[0-9]+$/ { print $2; exit }' "$TRAINEE_DRY" 2>/dev/null)
    out+="$h"$'\t'"${since:-$(date +%s)}"$'\n'
  done
  mkdir -p "${TRAINEE_DRY%/*}" && printf '%s' "$out" >"$TRAINEE_DRY.tmp" && mv "$TRAINEE_DRY.tmp" "$TRAINEE_DRY"
}

# trainee_ok <item json> <harness> -- rc 0 when the trainee harness may run the row: trainee_why (no
# harness, so no queue read a row: the caller asked ladder_open_why once) and its projects allowlist.
trainee_ok() {
  trainee_why "$1" >/dev/null && harness_project_why "$HARNESSES" "$2" "$(jq -r '.project // ""' <<<"$1")" >/dev/null
}

# trainee_queued_pick <harness> <item json lines> -> the first queued item, in queue order, the
# harness's trainees may run: unpinned, with points or a size (row, #pts/N or any #size/ tag; trainee_why
# judges the band), and trainee_ok.
trainee_queued_pick() {
  local it
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    ! item_pinned "$it" || continue
    trainee_ok "$it" "$1" && { echo "$it"; return 0; }
  done < <(jq -c 'select(((.points // "") | tostring | test("^[0-9]+$")) or ((.size // "") != "") or ((.task // "") | test("#(pts/[0-9]+|size/)"; "i")))' <<<"$2" 2>/dev/null)
  return 0
}

# trainee_board_pick <harness> <trainee_rows> [refused file] -> the first row, in their rank, the harness's
# trainees may run once promoted (its item as row_item builds it, trainee_row_why). With a file, each row
# trainee_why refuses, a verdict no harness changes, is added to it as "<project> TAB <key>", so the floor
# drops it before the next harness walks the board: three harnesses judged the same 430 rows, 47 s of a
# pass (2026-11-29, ar-6530).
trainee_board_pick() {
  local c rc
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    rc=0; trainee_row_why "$c" "$1" >/dev/null || rc=$?
    [ "$rc" != 0 ] || { echo "$c"; return 0; }
    [ "$rc" != 1 ] || [ -z "${3:-}" ] || jq -r '(.project // "") + "\t" + (.key // "")' <<<"$c" >>"$3"
  done < <(jq -c 'select((.text // "") | test("#(pts/[0-9]+|size/)"; "i"))' <<<"$2" 2>/dev/null)
  return 0
}

# trainee_row_why <candidate row> <harness>... -> why no trainee takes the board row, rc 1, or nothing
# (rc 0): the first refusal of trainee_why (which holds trainee_public_why), rc 1, then each harness's projects
# allowlist, rc 2. The verdict trainee_board_pick reads per harness, asked once for them all.
trainee_row_why() {
  local ri h row="$1"; shift
  ri=$(row_item "$row")
  trainee_why "$ri" || return 1
  for h in "$@"; do harness_project_why "$HARNESSES" "$h" "$(jq -r '.project // ""' <<<"$ri")" >/dev/null && return 0; done
  echo "no trainee harness takes its project"; return 2
}

# trainee_reason_key <why> -> the refusal with its row's own words taken out (a number, a file, a repo
# path), so rows refused for one reason count under one line.
trainee_reason_key() {
  sed -E 's#^its repo .* is not one a trainee#its repo is not one a trainee#
    s#^.* has no \.githooks/sensitive-tokens\.txt.*#its repo has no .githooks/sensitive-tokens.txt#
    s#^its words match .*#its words match the repo sensitive-tokens.txt#
    s#^it names [^,]*, which .* does not track$#it names a file which the repo does not track#
    s#^it names [^,]*, which (.*)#it names a file which \1#
    s#^its kind .* opens no PR#its kind opens no PR#
    s#^a ladder run took it once already .*#a ladder run took it once already#
    s#[0-9]+#N#g' <<<"$1"
}

# trainee_rows -> the board rows the trainee floor weighs, in RANK_JQ order: every open agent-lane row a
# worker takes (all_open) and the tier-3 rows (t3_rows), judged or not, since trainee_row_why is the trainee's rule and the promoted item still meets
# item_tier and trainee_public_why. The judged rows alone (day_picks) were about 9 a day of 653 open
# #pts/1-3 rows (2026-11-19). A verdict still holds a row as picks and t3_ready read it: `failed` (its
# session died), a `skip` the policy still defines for the row's current text on an ungated row, and on a
# gated row only a compliance_held skip (ar-10537).
# A triage_queued red is triage_promote's, as in picks.
trainee_rows() {
  local d prof w projects=() walks=() order
  d=$(scratch_mktemp -d) || return 1
  # One board read: the projects' order, and each row's full brief (row_item), which a row's own
  # .details carries only up to DISPATCH_DETAIL_CHARS. Without it no row can be judged as promote
  # would queue it, so a failed read fails the walk.
  notes board --json >"$d/board" 2>/dev/null || { echo "fleet-dispatch: trainee_rows: notes board --json failed" >&2; rm -rf "$d"; return 1; }
  # Both walks go one row at a time, so each runs once per project (ONLY_PROJECT), up to 8 at once,
  # the biggest board first. Whole-board, the two took 157 of trainee-pool's 172 s, past fleet-bench's
  # BENCH_TRAINEE_CMD timeout, agent-runtime's 1,409 agent rows the long pole (2026-11-23, ar-3988).
  # The gates are read once, before the walks fork: each walk read them itself, about 18 s each.
  # Each walk writes its own file: a row line can pass PIPE_BUF, so one pipe could tear it.
  # The board extras too (load_extras, and with them the gates): each walk read the whole board again
  # for them, 36 reads a pass (ar-4512). The forked walks see these locals, and so load none.
  local -A DET=() PLN=() PAR=() RNK=() FLT=() GAT=() RLD=()
  load_extras
  mapfile -t projects < <(for prof in $DISPATCH_PROFILES; do notes --profile "$prof" projects 2>/dev/null | cut -f1; done | awk 'NF && !seen[$0]++')
  order=$(jq -r '[.rows[]? | select(.state == "open") | .project] as $r
    | $ARGS.positional | to_entries | sort_by(.value as $p | [-($r | map(select(. == $p)) | length), .key]) | .[].value' "$d/board" --args "${projects[@]}" 2>/dev/null) &&
    [ -n "$order" ] || order=$(printf '%s\n' "${projects[@]}")
  mapfile -t projects <<<"$order"
  w=$(nproc 2>/dev/null || echo 1); [ "$w" -le 8 ] || w=8
  # Each project's t3 walk, then its open walk, in board order, as fan_out prints them: t3 first, since
  # unique_by keeps a row's first copy within its project, and a tier-3 row's copy carries its worker.
  for prof in "${projects[@]}"; do [ -z "$prof" ] || walks+=("t3"$'\t'"$prof" "open"$'\t'"$prof"); done
  fan_out "$w" trainee_walk -- "${walks[@]}" >"$d/rows" || { echo "fleet-dispatch: trainee_rows: a board walk failed" >&2; rm -rf "$d"; return 1; }
  # bounded: one line per dispatch policy rule; project area names, one per project
  jq -sc --slurpfile triage_queued <(triage_queued_json "$(cat "$d/rows")") --arg today "${DISPATCH_TODAY:-$(date +%F)}" --argjson prules "$(policy_rules)" --argjson games "$(dispatch_store game-areas <"$d/rows")" \
    --slurpfile v <(latest_verdicts) --slurpfile b "$d/board" "$RANK_JQ$ROW_JQ"'
    ($v | map({key: ([.project, .owner, .key] | tostring), value: .}) | from_entries) as $by
    | ($b[0].rows // [] | map(select(.id != null) | {key: ([.project, .owner, .id] | tostring), value: ((.details // []) | join("\n"))}) | from_entries) as $briefs
    | map(select(.owner == "agent" and (triage_queued | not)) | . as $c | $by[[.project, .owner, .key] | tostring] as $d
      | select($d == null or ($d.verdict != "failed" and (if $c.gated == true then ($d | compliance_held($c) | not)
          else $d.verdict != "skip" or (($d | usable($prules)) and ($d | holds($c))) == false end)))
      | . + {area: row_area($d; $games), brief: ($briefs[[.project, .owner, .key] | tostring] // "")}
      | if .why == null then rank_fields($today) else . end)
    | unique_by([.project, .key]) | rank | .[]' "$d/rows"
  rm -rf "$d"
}

# trainee_walk "<t3|open>\t<project>" -> one trainee_rows walk of one project's rows (t3_rows or all_open).
# Fails when the walk does.
trainee_walk() {
  if [ "${1%%$'\t'*}" = t3 ]; then
    ONLY_PROJECT=${1#*$'\t'} t3_rows '' | jq -c '. + {worker: "tier3", t3rank: [.rank, .prio, (0 - .order)]}'
  else
    ONLY_PROJECT=${1#*$'\t'} all_open
  fi
}

# trainee_pass_why <harness> -> rc 1 with why the floor passes over the harness (no lane sandbox, or
# ladder_open_why: its source shut, a provider hold, max_waiting), else rc 0. The floor and trainee-pool share it.
trainee_pass_why() {
  [ -n "$(harness_sandbox "$1")" ] || { echo "$1 runs in no lane sandbox"; return 1; }
  ladder_open_why "$1"
}

# trainee_next_picks <queued> <eligible> <harness>... -> one JSON line a harness, in the order given: the
# queued item trainee_queued_pick gives it, else the board row trainee_board_pick does, each taken off its
# list before the next harness, or none (with the why for a harness trainee_pass_why passes over, so the
# rows it would have shown stay for the harnesses after it, as on the floor). A snapshot: the floor
# re-reads each harness's room after every start, so a later harness can still differ.
trainee_next_picks() {
  local queued=$1 eligible=$2 h it why; shift 2
  for h; do
    if ! why=$(trainee_pass_why "$h"); then
      jq -nc --arg h "$h" --arg w "$why" '{harness: $h, from: null, why: $w}'
    elif it=$(trainee_queued_pick "$h" "$queued") && [ -n "$it" ]; then
      jq -c --arg h "$h" '{harness: $h, from: "queue", id: .slug, project, title}' <<<"$it"
      queued=$(jq -c --arg s "$(jq -r .slug <<<"$it")" 'select(.slug != $s)' <<<"$queued")
    elif it=$(trainee_board_pick "$h" "$eligible") && [ -n "$it" ]; then
      jq -c --arg h "$h" '{harness: $h, from: "board", id: .key, project, title: (.text | sub("^- \\[.\\] "; ""))}' <<<"$it"
      eligible=$(jq -c --arg k "$(jq -r .key <<<"$it")" --arg p "$(jq -r .project <<<"$it")" 'select(.key != $k or .project != $p)' <<<"$eligible")
    else jq -nc --arg h "$h" '{harness: $h, from: null}'; fi
  done
}

# trainee_route_holds <harness>... -> a JSON object, source -> why, for each source one of whose trainee routes
# is refused (ladder_route_why, the floor's own answer), so trainee-pool shows that source shut until the
# route's window resets and the readout and the pass say one thing (ar-7867).
trainee_route_holds() {
  local held='{}' src h why
  for h; do
    src=$(harness_source "$h"); [ -n "$src" ] || continue
    why=$(ladder_route_why "$h") || held=$(jq -c --arg s "$src" --arg w "${why#"$src: "}" '. + {($s): $w}' <<<"$held")
  done
  printf '%s\n' "$held"
}

# cmd_trainee_pool [--json] -- what the trainee floor draws from (trainee_rows, the floor's own read),
# how many a trainee takes, and how many each refusal turns away of the rest, by the checks the
# floor runs (trainee_row_why). One refusal a row, the first. Then per trainee source its slots (the
# source's cap and what it is computed from, claude-acct room --json), how many are busy (every item live
# on it, canaries too) and the next row each of its harnesses takes: the queued item trainee_queued_pick
# gives it, else the board row trainee_board_pick does, each taken off the lists as the floor does, the
# harnesses in the floor's order (trainee_harnesses), and none for one the floor passes over, with its why.
cmd_trainee_pool() {
  local hs=() row why n ok lines dir w f i pids=() eligible nexts=() srcs rooms
  trainee_load; load_kinds
  mapfile -t hs < <(trainee_harnesses)
  dir=$(scratch_mktemp -d) || return 1
  trainee_rows >"$dir/rows" || { rm -rf "$dir"; return 1; }
  sed -i '/^$/d' "$dir/rows"
  n=$(wc -l <"$dir/rows")
  # Each row's verdict stands alone, so the rows split over up to 8 cores: about 80 ms a row, and
  # 1,298 rows one at a time took 100 s, past fleet-bench's BENCH_TRAINEE_CMD timeout (2026-11-19).
  # Each row carries its rank, so the ones a trainee takes come back in board order for the next-row pick.
  w=$(nproc 2>/dev/null || echo 1); [ "$w" -le 8 ] || w=8
  awk '{ printf "%d\t%s\n", NR, $0 }' "$dir/rows" | split -n "r/$w" - "$dir/part."
  for f in "$dir"/part.*; do
    while IFS=$'\t' read -r i row; do
      if why=$(trainee_row_why "$row" "${hs[@]}"); then echo ok; printf '%s\t%s\n' "$i" "$row" >>"$f.ok"
      else trainee_reason_key "$why"; fi
    done <"$f" >"$f.out" &
    pids+=("$!")
  done
  [ "${#pids[@]}" = 0 ] || wait "${pids[@]}"
  ok=$(cat "$dir"/part.*.out 2>/dev/null | grep -cx ok) || true
  lines=$(cat "$dir"/part.*.out 2>/dev/null | grep -vx ok | grep . | sort | uniq -c | sort -rn | awk '{c=$1; $1=""; sub(/^ /,""); printf "%s\t%s\n", c, $0}') || true
  eligible=$(cat "$dir"/part.*.ok 2>/dev/null | sort -n | cut -f2-) || true
  rm -rf "$dir"
  local queued; queued=$(queued_items) || { echo "trainee pool: the queue's runnable items could not be read, so no next pick shows" >&2; return 1; }
  mapfile -t nexts < <(trainee_next_picks "$queued" "$eligible" "${hs[@]}")
  # The floor's own gate, read now: shut with its reason, or open. Its
  # room read (ACCT_ROWS), when it made one, gives the sources their slots; room --json exits 1 with no
  # account to pick, its answer still whole, so only an unreadable answer leaves the slots unknown.
  rooms=$(acct_rows)
  jq -e '.sources | type == "array"' <<<"$rooms" >/dev/null 2>&1 ||
    { echo "trainee pool: claude-acct room --json gave no answer, so no source shows its slots" >&2; rooms=null; }
  trainee_floor_why
  local floor=open floor_why=$FLOOR_WHY
  [ -z "$floor_why" ] || floor=shut
  # bounded: the held trainee routes, a handful
  srcs=$(printf '%s\n' "${nexts[@]}" | jq -sc --slurpfile H "$HARNESSES" --slurpfile rooms <(printf '%s\n' "$rooms") --argjson held "$(trainee_route_holds "${hs[@]}")" '
    group_by($H[0].harnesses[.harness].source // "")
    | map((.[0].harness | $H[0].harnesses[.].source // "") as $s | ($rooms[0].sources // [] | map(select(.name == $s)) | first) as $r
      | {name: (if $s == "" then null else $s end), slots: ($r.max_live // null), basis: ($r.max_live_basis // null),
         busy: ($r.live // null),
         room: (if $r.room.ok == true and $held[$s] then false else $r.room.ok end),
         why: ((if $r.room.ok == true then $held[$s] else null end) // $r.room.why // (if $s == "" then "the harness names no source" else "claude-acct room --json has no source \($s)" end)),
         next: .})')
  [[ "$srcs" == \[* ]] || srcs='[]'
  if [ "${1:-}" = --json ]; then
    # bounded: a number, flag or timestamp; harness names, one per harness
    jq -nc --slurpfile rows <(printf '%s\n' "$n") --argjson eligible "$ok" --arg l "$lines" --arg fs "$floor" --arg fw "$floor_why" --argjson srcs "$srcs" \
      '{rows: $rows[0], eligible: $eligible, floor: {state: $fs, why: $fw},
        refused: [$l | split("\n")[] | select(. != "") | split("\t") | {count: (.[0] | tonumber), why: .[1]}], sources: $srcs}'
    return 0
  fi
  echo "trainee pool: $ok of $n open agent-board rows (the ones the floor sees) are ones a trainee takes (harnesses: ${hs[*]:-none})"
  [ -z "$lines" ] || awk -F'\t' '{printf "  %4d  %s\n", $1, $2}' <<<"$lines"
  echo "trainee floor: $floor${floor_why:+, $floor_why}"
  jq -r '.[] | "source \(.name // "-"): \(if .slots then "\(.slots) slots (\(.basis))" else "no slot cap" end), \(.busy // "?") busy, \(if .room then "open" else "shut, \(.why)" end)",
    (.next[] | "  \(.harness) next: \(if .from == null then (if .why then "none, \(.why)" else "none it takes" end) else "\(.from) \(.project) \(.id): \(.title | .[0:80])" end)")' <<<"$srcs"
}

# row_item <candidate row> -> the queue item promote would make of it, as trainee_why reads one: its id
# the slug, its words then its full brief (trainee_rows' .brief, the detail lines promote copies) the
# task, and fill_day's cleanup and tier<N> tags. Judged on the words alone, a row whose brief named
# ~/.agent/outcomes was promoted for ocfree and then refused at start (ar-2488, 2026-11-23). A plan
# row's brief names its plan, outside the repo, so it is refused too: promote would queue its phase
# chain under other slugs, never the one item the floor starts. A row with no id gets no brief, as in promote.
row_item() {
  jq -c '(.text | sub("^- \\[.\\] "; "")) as $t | {slug: .key, project, title: $t, task: ($t + (if (.brief // "") != "" then "\n" + .brief else "" end)), mode: "",
    tags: ([if .cleanup == 0 then "cleanup" else empty end, if .tier then "tier\(.tier)" else empty end] | join(" "))}' <<<"$1"
}

# trainee_batch_start -- file and start one review of every waiting diff (trainee_waiting) once lanes.yaml
# trainee `review_batch` of them wait (1 by default: each as it comes), one waits while a trainee holds
# its max_waiting diffs, or the oldest has waited DISPATCH_TRAINEE_REVIEW_HOURS since it moved to review, so
# no slot and no diff stalls on a short batch: state read each pass, no timer. No other is filed while a
# batch item is open, nor while a trainee PR's owner runs (trainee_review_live). A batch item still
# queued (its start failed, say no account had room) is started here again each pass, never left to the
# normal queue, whose cap would hold it behind the pace target. Its brief is made from
# the waiting patches as it is filed (trainee_batch_task); it runs on claude at the reviewer lane's model
# while an account has room, else on lanes.yaml trainee `reviewer_fallback` (trainee_reviewer_pin, asked
# again each pass it is started). A row whose fix landed on main since its trainee's base is dropped before
# a new batch counts it (trainee_drop_landed). Rc FLOOR_SHUT when none is due.
trainee_batch_start() {
  local waiting n want max full='' h open slug model live oldest age=-1 aged why='' batch
  waiting=$(trainee_waiting); n=$(grep -c . <<<"$waiting" || true)
  [ "$n" -gt 0 ] || return "$FLOOR_SHUT"
  batch=$(agent-queue list --json --points --state active 2>/dev/null | jq -c 'select((" " + (.tags // "") + " ") | contains(" trainee-batch "))')
  if [ -n "$batch" ] && jq -se 'any(.[]; .state != "queued")' <<<"$batch" >/dev/null; then
    trainee_floor_log "$n diff(s) wait for the batch review already open"; return "$FLOOR_SHUT"
  fi
  live=$(trainee_review_live)
  [ -z "$live" ] || { trainee_floor_log "$n diff(s) wait while $live, the trainee review running, finishes"; return "$FLOOR_SHUT"; }
  if [ -n "$batch" ]; then
    batch=$(head -n 1 <<<"$batch"); slug=$(jq -r .slug <<<"$batch")
    if [ "$DRY" = 1 ]; then trainee_floor_log "would start $slug, the batch review still queued"; return "$FLOOR_SHUT"; fi
    local before=${STARTED:-0} rc
    # Started as the pin leaves it: the item read above predates it.
    trainee_reviewer_pin "$slug" && batch=$(agent-queue show "$slug" --json --points) ||
      { trainee_floor_log "could not pin $slug to its reviewer"; return 1; }
    BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$batch" 1; rc=$?
    [ "${STARTED:-0}" -gt "$before" ] || trainee_floor_log "$slug, the batch review still queued, did not start this pass"
    return "$rc"
  fi
  if trainee_drop_landed "$waiting"; then
    waiting=$(trainee_waiting); n=$(grep -c . <<<"$waiting" || true)
    [ "$n" -gt 0 ] || return "$FLOOR_SHUT"
  fi
  want=$(jq -r '.review_batch // 1' <<<"$TRAINEE_CONF"); max=$(jq -r '.max_waiting // 2' <<<"$TRAINEE_CONF")
  for h in $(jq -r '[.candidates[]?.harness] | unique[]' <<<"$TRAINEE_CONF"); do
    open=$(ladder_counts "$h") && [ "$open" -ge "$max" ] && { full=$h; break; }
  done
  oldest=$(jq -sr 'map(.review // empty) | min // empty' <<<"$waiting")
  [ -z "$oldest" ] || { oldest=$(date -d "$oldest" +%s 2>/dev/null) && age=$(( ($(date +%s) - oldest) / 3600 )); }
  [ "$age" -ge 0 ] && aged="${age}h" || aged=unknown
  if [ -n "$full" ]; then why=", as $full holds its max_waiting diffs"
  elif [ "$n" -lt "$want" ] && [ "$DISPATCH_TRAINEE_REVIEW_HOURS" -gt 0 ] && [ "$age" -ge "$DISPATCH_TRAINEE_REVIEW_HOURS" ]; then
    why=", as the oldest has waited ${age}h (DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS)"
  fi
  [ "$n" -ge "$want" ] || [ -n "$why" ] ||
    { trainee_floor_log "$n of review_batch $want diffs wait, the oldest $aged of DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS, and no trainee holds its max_waiting diffs" "$n of review_batch $want diffs wait, none past DISPATCH_TRAINEE_REVIEW_HOURS=$DISPATCH_TRAINEE_REVIEW_HOURS, and no trainee holds its max_waiting diffs"; return "$FLOOR_SHUT"; }
  model=$(jq -r '.reviewer_model // empty' <<<"$TRAINEE_CONF")
  [ -n "$model" ] || { trainee_floor_log "$n diff(s) wait, and lanes.yaml names no trainee reviewer"; return "$FLOOR_SHUT"; }
  slug="trainee-batch-$(date +%Y%m%d-%H%M%S)"
  if [ "$DRY" = 1 ]; then trainee_floor_log "would file and start $slug, a review of $n diff(s)"; return "$FLOOR_SHUT"; fi; unset NEXT_QUEUED   # the batch filed below changes the queue (pass_queue)
  # A batch ends in verdicts on other runs' PRs, never a PR of its own: kind check, so its close reads unrated, not no-pr (ar-8838).
  AGENT_QUEUE_START=0 agent-queue add --from trainee --project "$(head -n 1 <<<"$waiting" | jq -r .project)" --priority high \
    --tags "trainee-review trainee-batch tier1" --slug "$slug" --title "check(trainee): review $n trainee diff(s)" \
    -- "$(trainee_batch_task "$slug" "$waiting")" >/dev/null &&
    trainee_reviewer_pin "$slug" || { trainee_floor_log "could not file $slug" "could not file the batch review"; return 1; }
  trainee_floor_log "$slug reviews $n diff(s)$why" ""
  BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$(agent-queue show "$slug" --json --points)" 1
}

# trainee_reviewer_pin <batch slug> -- pin the batch review to the harness that reviews it this pass:
# claude at the reviewer lane's model while an account has room (acct_room, the answer start_item gets),
# else lanes.yaml trainee `reviewer_fallback` (codex:sol), so a spent Claude week stalls neither the
# review nor the trainee slots its waiting diffs hold (plan trainee-steady-queue P4). Unreadable usage
# (acct_room rc 2) stays on claude, since start_item holds every start then. With no fallback it stays on
# claude and waits for room, as before. `routed=` is cleared, so item_pinned reads the pin as one.
trainee_reviewer_pin() {
  local slug=$1 h=claude m fb ACCT_ROWS='' ACCT_DIR='' ACCT_WHY='' ACCT_PAST_PACE=0 rc=0
  m=$(jq -r '.reviewer_model // empty' <<<"$TRAINEE_CONF")
  fb=$(jq -r '.reviewer_fallback // empty | select(.harness and .model) | "\(.harness):\(.model)"' <<<"$TRAINEE_CONF" 2>/dev/null)
  if [ -n "$fb" ]; then
    acct_room || rc=$?
    if [ "$rc" = 1 ]; then
      h=${fb%%:*} m=${fb#*:}
      say "trainee floor: $slug, the batch review, goes to $h ($m), lanes.yaml trainee reviewer_fallback: no Claude account has room (${ACCT_WHY:-no reason given})"
    fi
  fi
  agent-queue set "$slug" "agent=$h" "model=$m" routed= >/dev/null
}

# trainee_review_live -> the slug of the trainee review session running now, or nothing: a batch review,
# or the lander or fix-ci session of a trainee's PR (own_parked_pr stamps its pr_owner). The trainee
# floor runs one at a time past the pace target, so Claude spends at most one session on trainee output.
trainee_review_live() {
  agent-queue list --json --state running 2>/dev/null |
    jq -rn 'first(inputs | select(((" " + (.tags // "") + " ") | contains(" trainee-batch ")) or ((.trainee // "") != "" and (.pr_owner // "") != ""))) | .slug'
  return 0
}

# trainee_land_items -> the queued lander and fix-ci items of trainee PRs, one json line each.
trainee_land_items() {
  agent-queue list --json --points --state queued 2>/dev/null | jq -c 'select((.trainee // "") != "" and (.pr_owner // "") != "" and (.pr // "") != "")'
}

# trainee_land_start -- start one queued lander or fix-ci session of a trainee's PR, the first nothing
# holds (own_parked_pr requeued it), on the trainee floor, past the pace target as the batch review is,
# while no trainee review runs (trainee_review_live): #2639, a green trainee PR, waited a day behind the old
# queue cap and the target, and no trainee run counts until its PR lands. Rc FLOOR_SHUT when none starts.
trainee_land_start() {
  local items live
  items=$(trainee_land_items)
  [ -n "$items" ] || return "$FLOOR_SHUT"
  live=$(trainee_review_live)
  [ -z "$live" ] || { say "trainee floor: $(grep -c . <<<"$items") trainee PR session(s) wait while $live, the trainee review running, finishes"; return "$FLOOR_SHUT"; }
  BATCH_PASS=1 FLOOR_QUIET=1 UNITS_FREE=2 start_items "$items" 1
}

# trainee_dry <cut epoch> -> one line per harness dry since before <cut>: it had a slot and found no
# queued or board row it takes on every pass since (TRAINEE_DRY, trainee_dry_mark), so its free key
# sit idle. A dry pool is a supply level no run start clears: starved prints it beside the dead holds, and it trips nothing.
trainee_dry() {
  local h since
  [ -s "$TRAINEE_DRY" ] || return 0
  while IFS=$'\t' read -r h since; do
    [[ "$since" =~ ^[0-9]+$ ]] && [ "$since" -le "$1" ] || continue
    echo "trainee pool dry since $(date -d "@$since" '+%F %H:%M'): $h had a slot and no queued or board row a trainee takes (fleet-dispatch trainee-pool names each refusal)"
  done <"$TRAINEE_DRY"
}

# direct_why <item json> <harness> <model> <verdict> -> why the pair cannot run the item directly, rc 1,
# or nothing. A trainee pair that model-lane score promoted for a class (the ladder's third rung) is in
# the verdict's `direct` for that class, apart from a lane's `promoted`, which is no licence to land
# unreviewed; it runs a row ladder_row_why lets through, of any #pts, still in its sandbox, tier-capped
# and inside the harness's ladder slots (ladder_open_why), and its diff lands on CI with no review (the direct-land verb, fleet src/dispatch/direct.rs).
direct_why() {
  local it="$1" pair="$2:$3" verdict="${4:-}"
  [ -n "$(harness_sandbox "$2")" ] || { echo "$2 runs in no lane sandbox"; return 1; }
  jq -e --arg p "$pair" 'any(.direct[]?; . == $p)' <<<"${verdict:-null}" >/dev/null 2>&1 ||
    { echo "model-lane promoted $pair for no class of this item"; return 1; }
  ladder_row_why "$it" "a direct run" || return 1
  trainee_load
  ladder_open_why "$2"
}

# ladder_row_why <item json> <who> [tiers] [tier3 share] -> why no sandboxed ladder run (a trainee's or
# a direct one) takes the item, rc 1, or nothing: it takes a row whose kind opens a PR at a tier in
# <tiers> (default 1), not a plan, a canary, a verify or review item, one that names its own model, or
# one a ladder run took before (`trainee:` or `direct:`, or a lane trainee run in model-lane's log under its
# slug, so a rejected or failed row goes to claude).
# With a share N above 0, a tier-3 row tier3_pick takes is let through too. <who> names the run.
ladder_row_why() {
  local it="$1" who="$2" tiers="${3:-1}" share="${4:-0}" tags tier prev
  tags=" $(jq -r '.tags // ""' <<<"$it") "
  ! is_canary "$it" && [[ "$tags" != *" trainee-review "* && "$tags" != *" verify "* && "$tags" != *" validate "* ]] ||
    { echo "it is a canary, verify, validate or review item"; return 1; }
  prev=$(jq -r '.trainee // .direct // empty' <<<"$it")
  [ -z "$prev" ] || { echo "a ladder run took it once already ($prev)"; return 1; }
  trainee_load
  [ -z "$TRAINEE_TRIED" ] || ! grep -qxF -- "$(jq -r '.slug // "-"' <<<"$it")" <<<"$TRAINEE_TRIED" || { echo "a ladder run took it once already (model-lane's run log)"; return 1; }
  [ -z "$(dispatch_store claude-pin <<<"$it")" ] || { echo "it names its own model"; return 1; }
  [ "$(jq -r .mode <<<"$it")" != plan ] || { echo "it is a plan item"; return 1; }
  tier=$(item_tier "$it")
  if [[ " $tiers " != *" $tier "* ]] && ! { [ "$tier" = 3 ] && tier3_pick "$it" "$share"; }; then
    echo "it is tier $tier, and $who takes tier ${tiers// /, } only$([ "$share" -gt 0 ] && echo ", and one tier-3 cleanup row in $share")"
    return 1
  fi
  load_kinds
  kind_opens_pr "$it" || [ "${KIND_EXIT[$(item_kind "$it")]:-}" = report ] || { echo "its kind $(item_kind "$it") opens no PR"; return 1; }
}

# tier3_pick <item json> <share> -> rc 0 when a ladder run takes the tier-3 row: share is above 0,
# cleanup_row accepts it (a fix, chore or deleting refactor on a cleanup project that names no shared
# infrastructure), and the cksum of its slug (salted) is a multiple of share, so one such row in share trains.
tier3_pick() {
  local n
  [ "${2:-0}" -gt 0 ] || return 1
  [ "$(cleanup_row "$(jq -r '.project // ""' <<<"$1")" "$(jq -r '[.title // empty, .task // empty] | join(" ")' <<<"$1")")" = 0 ] || return 1
  # Salted, so the sample is apart from route's model pick, which takes the bare slug's cksum.
  n=$(cksum <<<"tier3:$(jq -r .slug <<<"$1")" | cut -d' ' -f1)
  [ $((n % $2)) = 0 ]
}

# ladder_counts <harness> -> the rows a ladder run took on the harness (trainee: or direct:) whose run has
# ended and that wait, in review or on an ask, to be landed or sent back; rc 1 when the queue is unreadable.
# A waiting diff spends nothing on its source, so it holds no live slot (trainee-steady-queue P1); the live
# ones are the source's (claude-acct room --source).
ladder_counts() {
  shared_read active-queue active_items | dispatch_store ladder-counts --harness "$1"
}

# provider_hold_why <source> -> why the source takes no start, rc 0, or nothing, rc 1: a run on it ended
# on a provider refusal (end_reason provider) and its window has not reset (provider_hold_scan). It holds
# route and the ladder floors only; a hand `start --harness` ignores it, like every room check. The
# 11-19 canary lane sent 8 runs into one spent 5h budget, each dying at its first message. The ledger
# read is the store op's (fleet/src/dispatch/ladder.rs); only its rc 1 is "no hold", so an op that
# fails (a build without it answers 64) holds the source instead of sending runs into a refusal.
provider_hold_why() {
  local rc=0
  dispatch_store provider-hold --ends "$PROVIDER_ENDS" -- "${1:-}" || rc=$?
  [ "$rc" != 1 ] || return 1
  [ "$rc" = 0 ] || echo "the provider-hold check of ${1:-} failed (exit $rc), so it takes no start"
}

# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing. It is open when:
#  - lanes.yaml has a trainee block (model-lane prints {} when it is off or malformed), so the off switch,
#    `candidates: []`, stops a direct run too, which lands with no review,
#  - its source is not held (provider_hold_why),
#  - its source has room (`claude-acct room --source`): the source's cap, computed in the sources file from
#    the provider's published limit, less every item live on it, canaries and other harnesses included,
#    so a trainee's slots are what the canaries leave (trainee-steady-queue P3); a source with no such cap
#    takes trainees while its pace and budget have room (no hand-set count, ar-8419),
#  - no route of its trainee models is refused (ladder_route_why),
#  - it holds fewer waiting diffs than the block's `max_waiting` (2 when unset), so a review that waits on
#    claude stops a harness only once that many of its diffs wait, never at its first.
ladder_open_why() {
  local h="$1" waiting max src hold why row rc
  jq -e '[.candidates[]?] | length > 0' <<<"${TRAINEE_CONF:-null}" >/dev/null 2>&1 ||
    { echo "lanes.yaml has no trainee: lane (model-lane trainee)"; return 1; }
  src=$(harness_source "$h")
  [ -n "$src" ] || { echo "$h has no source in $HARNESSES"; return 1; }
  hold=$(provider_hold_why "$src") && { echo "$h: $hold"; return 1; }
  row=$(claude-acct room --source "$src" --json 2>/dev/null); rc=$?
  why=$(jq -r 'if .room.ok | not then .room.why // empty else empty end' <<<"$row" 2>/dev/null) || why=''
  [ "$rc" = 0 ] && [ -z "$why" ] || { echo "$h: $src: ${why:-claude-acct room --source gave no answer}"; return 1; }
  why=$(ladder_route_why "$h") || { echo "$h: $why"; return 1; }
  waiting=$(ladder_counts "$h") || { echo "the queue is unreadable, so $h's ladder rows are unknown"; return 1; }
  max=$(jq -r '.max_waiting // 2' <<<"$TRAINEE_CONF")
  [ "$waiting" -lt "$max" ] || { echo "$h holds $waiting waiting diffs, its max_waiting in lanes.yaml"; return 1; }
}

# ladder_route_why <harness> -> the first refusal of a route among the harness's trainee models (lanes.yaml
# candidates), route_held_why's answer, the one gateway_launch and the canary top-up read, rc 1, or nothing.
# One refused route shuts the harness: route picks its model by the slug, so a row the floor promoted
# could draw the refused one and wait in the queue. Go's monthly limit refused every go route while
# trainee-pool read go open (ar-7867).
ladder_route_why() {
  local m src why
  src=$(harness_source "$1")
  while IFS= read -r m; do
    why=$(route_held_why "$1" "$m" "$src") && { echo "$why"; return 1; }
  done < <(jq -r --arg h "$1" '.candidates[]? | select(.harness == $h) | .model // empty' <<<"$TRAINEE_CONF" 2>/dev/null)
  return 0
}

# ladder_back <slug> <note> [cause] -- a ladder run's row back to the normal queue on claude, the note saying
# why; agent-queue move reads the running -> queued step as a redo on the run, which model-lane counts, with
# that cause (MOVE_CAUSES; requeue when none). An [end] (an outside_ends one) is recorded on the item, and an UNRATED_ENDS
# one files the run unrated by itself.
ladder_back() {
  agent-queue set "$1" agent=claude model= pin= routed= "note=$2" >/dev/null && agent-queue move "$1" queued ${3:+--cause "$3"} ${4:+--end "$4"} >/dev/null
}
