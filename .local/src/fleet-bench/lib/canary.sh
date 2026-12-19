# shellcheck shell=bash
# fleet-bench lib/canary.sh: The weekly canary eval set and its scoring: the canary list, verify, start, score, verdict, matrix, dream and shepherd subcommands, and the scorecard canary sections.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

canary_task() { canary_tasks "$1"; }

# canary_repo <project> -> the project's checkout from the project map, else the caller's repo
canary_repo() { canary_repo_mapped "$1" || git rev-parse --show-toplevel 2>/dev/null; }

# canary_repo_mapped <project> -> its checkout from BENCH_PROJECT_MAP alone (canary harvest: never the history of the repo it runs in)
canary_repo_mapped() {
  local dir
  dir=$(jq -r --arg p "$1" 'first(.paths // {} | to_entries[] | select(.value == $p) | .key) // empty' "$BENCH_PROJECT_MAP" 2>/dev/null)
  [ -n "$dir" ] && [ -d "$dir" ] && printf '%s' "$dir"
}

# canary_script <name> -> the path of an answer-key script in BENCH_CANARY_ORACLES (a bare file name, no path)
canary_script() {
  # Non-empty: `bash -s` on an empty stdin exits 0, which would score every run a pass.
  [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]] && [ -s "$BENCH_CANARY_ORACLES/$1" ] || { say "canary: no oracle script $1 in $BENCH_CANARY_ORACLES"; return 1; }
  printf '%s/%s' "$BENCH_CANARY_ORACLES" "$1"
}

# canary_vendor <tree> -> the tree's tests/vendor made a link to its main checkout's (bats and its
# helpers: gitignored, and the lane sandbox has no network to fetch them), which the gateway sandbox
# profile reads (allowRead). Whatever stood there goes, so a tests/vendor the run made itself can neither
# hide bats from the oracle nor stand in a bats of its own, even one it committed (ar-3777). Nothing to do
# when the main checkout has no bats, when the tree is that checkout, or when the task's base tracks files
# under tests/vendor. An older base ignores only `tests/vendor/`, which a link does not match, so the link
# goes in the repo's info/exclude there: a tree left by a run that never scored still reads clean to wt reap.
# Run only on a tree canary start and score own (start's, score's when it resets, verify's throwaway).
canary_vendor() {
  local v="$1/tests/vendor" src ex
  src=$(main_checkout "$1") || return 0
  src=$(realpath -e -- "$src/tests/vendor" 2>/dev/null) && [ -x "$src/bats-core/bin/bats" ] || return 0
  [ "$(realpath -m -- "$v")" != "$src" ] && [ -z "$(git -C "$1" ls-tree --name-only "$2" -- tests/vendor)" ] || return 0
  rm -rf -- "$v" && mkdir -p -- "$1/tests" && ln -s -- "$src" "$v" || return 1
  git -C "$1" check-ignore -q tests/vendor && return 0
  ex=$(git -C "$1" rev-parse --path-format=absolute --git-path info/exclude) && mkdir -p -- "${ex%/*}" && echo tests/vendor >>"$ex"
}

# canary_oracle <task> <tree> <log> -> lays the oracle paths from merge over the tree (a task with a merge
# and paths), runs its command there under BENCH_CANARY_TIMEOUT (inside BENCH_CANARY_WRAP when set), with
# its oracle.script on stdin when it has one, and returns its exit (98 when the overlay or the script
# fails, or the command is a tests/vendor runner the tree lacks, canary_vendor's to lay: a broken task or
# an oracle that could not run, not a failed session)
canary_oracle() {
  local merge paths=() cmd=() wrap=() script=/dev/null
  merge=$(jq -r '.merge // empty' <<<"$1")
  mapfile -t paths < <(jq -r '.oracle.paths[]' <<<"$1")
  mapfile -t cmd < <(jq -r '.oracle.cmd[]' <<<"$1")
  [ -z "$merge" ] || [ "${#paths[@]}" = 0 ] || git -C "$2" checkout -q "$merge" -- "${paths[@]}" 2>>"$3" || return 98
  [[ "${cmd[0]}" != tests/vendor/* ]] || [ -x "$2/${cmd[0]}" ] ||
    { echo "oracle: ${cmd[0]} is missing, so the oracle could not run" >>"$3"; return 98; }
  [ -z "$(jq -r '.oracle.script // empty' <<<"$1")" ] || script=$(canary_script "$(jq -r .oracle.script <<<"$1")" 2>>"$3") || return 98
  [ -z "$BENCH_CANARY_WRAP" ] || wrap=(bash -c "$BENCH_CANARY_WRAP \"\$@\"" oracle)
  (cd "$2" && timeout "$BENCH_CANARY_TIMEOUT" "${wrap[@]}" "${cmd[@]}" <"$script") >>"$3" 2>&1
}

# canary_answer <task> <tree> <log> -> writes the task's known answer into the tree: its merge for a task
# that has one (the whole tree, as verify always did), else oracle.answer's script run there
canary_answer() {
  local cmd=() script
  if [ -n "$(jq -r '.merge // empty' <<<"$1")" ]; then
    git -C "$2" checkout -q -f --detach "$(jq -r .merge <<<"$1")" 2>>"$3" && git -C "$2" clean -qfd; return
  fi
  mapfile -t cmd < <(jq -r '.oracle.answer.cmd[]' <<<"$1")
  script=$(canary_script "$(jq -r .oracle.answer.script <<<"$1")" 2>>"$3") || return 98
  (cd "$2" && "${cmd[@]}" <"$script") >>"$3" 2>&1
}

# canary_lane -> {harness, model, effort, session_id, end_reason} of the run scoring now: harness and model from what
# the launcher started (BENCH_CANARY_HARNESS and _MODEL, fleet-dispatch's tail: a run that ends in seconds scores before
# the start records them on the item), else from its queue item; effort and end_reason (why the session ended: the one
# record, which fleet-dispatch record-end writes in the canary tail) from the item. With no item the harness is codex
# when CODEX_THREAD_ID is set, else claude. The session is that harness's own id, else the newest one claimed on the item.
canary_lane() {
  local it=null
  [ -z "${AGENT_QUEUE_ITEM:-}" ] || it=$($BENCH_CANARY_QUEUE_CMD show "$AGENT_QUEUE_ITEM" --json 2>/dev/null | jq -ce objects) || it=null
  jq -nc --slurpfile it <(printf '%s\n' "$it") --arg cx "${CODEX_THREAD_ID:-}" --arg cl "${CLAUDE_CODE_SESSION_ID:-}" --arg eh "$BENCH_CANARY_HARNESS" --arg em "$BENCH_CANARY_MODEL" '
    def nz: if . == "" then null else . end;
    ($eh | nz // $it[0].agent // (if $cx != "" then "codex" else "claude" end)) as $h
    | {harness: $h, model: ($em | nz // $it[0].model // null | nz), effort: ($it[0].effort // null | nz), end_reason: ($it[0].end_reason // null | nz),
       context: ($it[0].context // null | nz),
       session_id: ((if $h == "claude" then $cl elif $h == "codex" then $cx else "" end | nz)
                    // ($it[0].sessions // "" | split(" ") | map(select(length > 0)) | last))}'
}

# canary_opened <lane json> -> a JSON array of the instruction text a claude run opened, from its transcript
# so far (score runs inside the session): each .md path a Read named or a Bash command line named (no glob or regex), and `skill:<name>`
# for each Skill call, sorted and unique; null for another harness or a transcript not found. A line still being written is skipped, not the audit. The leak audit of the
# context conditions (plan pasted-content-id-454e-post-lauren-memoized-sky P3): a domain or minimal run that opened a
# skill or the global CLAUDE.md read text its condition left out, and across full runs it names the text never opened.
# The main thread only: a subagent's reads are in its own file.
canary_opened() {
  local h sid tr
  IFS=$'\t' read -r h sid < <(jq -r '[.harness, .session_id // ""] | @tsv' <<<"$1")
  [ "$h" = claude ] && [ -n "$sid" ] && tr=$("$BENCH_BIN/agent-core" transcript "$sid") && [ -n "$tr" ] || { echo null; return 0; }
  jq -Rcn '[inputs | fromjson? | objects | select(.type == "assistant") | .message.content[]? | select(.type? == "tool_use")
      | if .name == "Read" then (.input.file_path // "" | select(endswith(".md")))
        elif .name == "Skill" then "skill:\(.input.skill // "?")"
        elif .name == "Bash" then (.input.command // "" | scan("[^\\s\"\u0027`;|&()<>=]+\\.md(?![\\w.])"))
        else empty end | select(test("[*\\\\]") | not)] | unique' "$tr" 2>/dev/null || echo null
}

# canary start <id>: the session's own worktree, clean, moved to the task's base (detached), tests/vendor linked in.
# The caller's place (its branch, else its commit) is kept in the tree's own git dir (canary_mark) for score to put
# back (ar-5935: a detached session tree lost its branch); a second start keeps the first one's. A start that fails
# after its checkout puts the tree back there.
# A base that leaves untracked a path HEAD tracks is refused and the tree put back: git could not remove a directory
# that is not empty (a populated submodule at a base before it was one, muxpoon in ar-5933), which score's clean
# would delete, and the run would start on a tree that is not base. Files HEAD ignored in such a directory (built
# output whose .gitignore the base removes: .local/src/fleet/target/, ar-9660) are moved aside first (canary_clear_ignored),
# and canary_restore moves them back.
canary_start() {
  local t top base orig from left mark ign=()
  t=$(canary_task "${1:?usage: fleet-bench canary start <id>}") || return 2
  top=$(git rev-parse --show-toplevel 2>/dev/null) || { say "canary start: not in a git worktree"; return 2; }
  base=$(jq -r .base <<<"$t")
  git -C "$top" cat-file -e "$base^{commit}" 2>/dev/null || { say "canary start: $top has no commit $base"; return 2; }
  [ -z "$(git -C "$top" status --porcelain)" ] || { say "canary start: $top has uncommitted changes"; return 2; }
  mark=$(canary_mark "$top") || return 1
  # A record counts only while HEAD is the base it was left at, detached: an earlier start's. Anywhere else the
  # caller is where it stands (a branch by its full ref, since --short can print an ambiguous heads/<name>).
  orig=$(canary_marked "$top") ||
    { orig=$(git -C "$top" symbolic-ref -q HEAD) && orig=${orig#refs/heads/}; } || orig=$(git -C "$top" rev-parse HEAD) || return 1
  # Written before the checkout, so a start killed between the two still knows where to go back to.
  printf '%s\t%s\n' "$orig" "$(git -C "$top" rev-parse "$base^{commit}")" >"$mark" || { say "canary start: could not record $orig in $mark"; return 1; }
  from=$(git -C "$top" rev-parse HEAD) || return 1
  # Listed before the checkout, while the .gitignore that ignores them is still in the tree.
  mapfile -d '' -t ign < <(git -C "$top" ls-files -z --others --ignored --exclude-standard --directory)
  git -C "$top" checkout -q --detach "$base" || { rm -f "$mark"; return 1; }
  left=$(canary_left "$top" "$from")
  if [ -n "$left" ] && [ "${#ign[@]}" -gt 0 ] && canary_clear_ignored "$top" "$left" "${ign[@]}"; then
    left=$(canary_left "$top" "$from")
  fi
  left=$(paste -sd ' ' <<<"$left")
  if [ -n "$left" ]; then
    canary_restore "$top" "$orig" || { say "canary start: $base leaves $left untracked in $top, and $top could not be put back at $orig"; return 1; }
    say "canary start: $base leaves $left untracked in $top (git could not remove a tracked directory that is not empty: a submodule's copy, or a repo in its ignored files), so $top stays at $orig"; return 2
  fi
  # Here, outside the lane sandbox, so the run can run the tests its brief names (canary_vendor).
  canary_vendor "$top" "$base" || {
    canary_restore "$top" "$orig" || say "canary start: $top could not be put back at $orig"
    say "canary start: could not link $top/tests/vendor, so the run would have no bats"; return 1; }
  printf 'canary %s: %s is at %s\n%s\n' "$1" "$top" "${base:0:10}" "$(jq -r .task <<<"$t")"
}

# canary_left <tree> <from> -> each path untracked in the tree now that commit <from> tracked, one a line
canary_left() {
  git -C "$1" -c core.quotePath=false ls-files --others --exclude-standard --directory | while IFS= read -r p; do
    [ -z "$(git -C "$1" ls-tree --name-only "$2" -- "${p%/}")" ] || printf '%s\n' "${p%/}"
  done
}

# canary_kept <tree> -> the directory in the tree's own git dir that holds what canary_clear_ignored moved aside, at
# its path in the tree; <dir>.list names each moved path, NUL-separated
canary_kept() { git -C "$1" rev-parse --path-format=absolute --git-path fleet-bench-canary-kept; }
# canary_kept_note <tree> -> "; the ignored files ... wait in <canary_kept>" when canary start moved some aside, else
# nothing: canary start writes its mark before it moves any, so this rides on the marked tree's line
canary_kept_note() {
  local k; k=$(canary_kept "$1") && [ -s "$k.list" ] || return 0
  printf '; the ignored files canary start moved aside wait in %s' "$k"
}

# canary_clear_ignored <tree> <left> <ignored>... -> each <ignored> path (HEAD's, listed before the checkout) inside a
# <left> path moved to canary_kept, then the left paths' emptied directories removed, as the checkout would have
# removed them. A .git anywhere under a left path (a submodule's copy, a repo) moves nothing, rc 1, so the refusal
# leaves the tree as it found it. Start's clean check means nothing else untracked was in the tree at HEAD.
canary_clear_ignored() {
  local top=$1 left=$2 l p kept moved=()
  shift 2
  while IFS= read -r l; do
    [ -z "$(find "$top/$l" -name .git -print -quit 2>/dev/null)" ] || return 1
    for p in "$@"; do
      p=${p%/}
      case "$p" in "$l" | "$l"/*) moved+=("$p") ;; esac
    done
  done <<<"$left"
  [ "${#moved[@]}" -gt 0 ] || return 1
  kept=$(canary_kept "$top") || return 1
  for p in "${moved[@]}"; do
    mkdir -p "$kept/$(dirname -- "$p")" && mv -- "$top/$p" "$kept/$p" && printf '%s\0' "$p" >>"$kept.list" ||
      { say "canary start: could not move $top/$p aside to $kept"; return 1; }
  done
  while IFS= read -r l; do
    [ ! -d "$top/$l" ] || find "$top/$l" -depth -type d -empty -delete
  done <<<"$left"
}

# canary_unkeep <tree> -> each path canary_clear_ignored moved aside moved back into the tree, and canary_kept
# removed; a path the tree holds again is left in canary_kept, said
canary_unkeep() {
  local kept p left=0
  kept=$(canary_kept "$1") && [ -s "$kept.list" ] || return 0
  while IFS= read -r -d '' p; do
    if [ -e "$1/$p" ] || ! { mkdir -p "$1/$(dirname -- "$p")" && mv -- "$kept/$p" "$1/$p"; }; then
      say "canary: could not move $p back into $1, so it stays in $kept"; left=1
    fi
  done <"$kept.list"
  [ "$left" = 1 ] || rm -rf -- "$kept" "$kept.list"
}

# canary_mark <tree> -> the file in the tree's own git dir (per worktree) that holds `<place>\t<base sha>`: where
# canary start found the tree, and the base it moved it to
canary_mark() { git -C "$1" rev-parse --path-format=absolute --git-path fleet-bench-canary; }

# canary_marked <tree> -> the place canary start found the tree at, when its record names the commit the
# tree is detached at now; rc 1 for none, or for a stale one (a tree that has moved since, ar-5935)
canary_marked() {
  local m place sha
  m=$(canary_mark "$1") && [ -s "$m" ] && IFS=$'\t' read -r place sha <"$m" && [ -n "$place" ] || return 1
  ! git -C "$1" symbolic-ref -q HEAD >/dev/null && [ "$(git -C "$1" rev-parse HEAD)" = "$sha" ] && printf '%s\n' "$place"
}

# canary_restore <tree> <place> -> the tree checked out at <place> (a branch it attaches, else a commit,
# detached), what canary start moved aside back in it (canary_unkeep), and its canary_mark removed; rc 1 when the
# checkout fails, the mark kept
canary_restore() {
  if git -C "$1" show-ref --verify -q "refs/heads/$2"; then git -C "$1" checkout -q "$2" --
  else git -C "$1" checkout -q --detach "$2" --; fi || return 1
  canary_unkeep "$1"
  rm -f "$(canary_mark "$1")"
}

# canary_keep <tree> <base> <patch> -> the run's own diff from base saved to <patch>, before the oracle
# is laid over the tree, so it holds neither the PR's tests nor what they write; rc 1, saying why, when
# the tree is to stay as the run left it. canary score resets only a linked worktree detached at a
# canary start: in a main checkout, or on a branch, the reset would discard real work.
canary_keep() {
  is_linked_checkout "$1" ||
    { say "canary score: $1 is no linked worktree, so it stays as the run left it"; return 1; }
  ! git -C "$1" symbolic-ref -q HEAD >/dev/null ||
    { say "canary score: $1 is on a branch, not detached by canary start, so it stays as the run left it"; return 1; }
  # Staged only to diff the untracked files too, then unstaged, so the oracle runs on the tree as it was.
  git -C "$1" add -A && git -C "$1" diff --cached --no-ext-diff --no-textconv --src-prefix=a/ --dst-prefix=b/ "$2" >"$3" &&
    git -C "$1" reset -q || { say "canary score: could not save the run's diff, so $1 stays as the run left it"; return 1; }
}

# canary score <id>: run the oracle over the session's tree and append one score row, then put the tree
# back where canary start found it (its branch, canary_mark), clean, so wt reaps it as landed (a dirty one was held forever: 23 of 134
# held trees on 2026-11-18); the run's diff stays as <run>.patch beside its log (canary_keep). A run is
# the queue item ($AGENT_QUEUE_ITEM) or the task and week, and it scores once: a second score is refused, unless
# the first was not run (pass null): that run is queued again (fleet-dispatch canary-close), and its next run scores.
# Why the session ended is the item's end_reason, which fleet-dispatch's canary tail writes from the harness's
# record once the run is over (record-end); none is unknown, and the oracle alone scores it. The row keeps it
# as end_reason, and an end in the canary profile's outside_ends scores pass null, not run, whatever the oracle said. An oracle it cannot lay or run (rc 98: a path the merge lacks, no runner) is a row too, read instrument, so canary-close can close the item (with none it sat STALLED, ar-5878). A
# positive control run (canary_control) is marked control, and when it fails it says that its whole week now
# reads instrument (canary_graded).
canary_score() {
  local t top run log rc=0 cfg r repos lane base reset=1 id="${1:-}" end='' pass verdict control orig
  t=$(canary_task "${id:?usage: fleet-bench canary score <id>}") || return 2
  [ $# -eq 1 ] || { say "usage: fleet-bench canary score <id>"; return 2; }
  top=$(git rev-parse --show-toplevel 2>/dev/null) || { say "canary score: not in a git worktree"; return 2; }
  run=${AGENT_QUEUE_ITEM:-canary-$id-$(canary_week)}
  if [ -s "$CANARY" ] && jq -e --arg r "$run" 'select(.run == $r and .pass != null)' "$CANARY" >/dev/null 2>&1; then
    say "canary score: $run is already scored"; return 3
  fi
  # A run of a queue item names its model: a row without one says nothing about what ran, so the tree is left as the run
  # made it (nothing laid, nothing reset) until the item has one.
  lane=$(canary_lane)
  if [ -n "${AGENT_QUEUE_ITEM:-}" ] && [ -z "$(jq -r '.model // empty' <<<"$lane")" ]; then
    say "canary score: $run records no model (queue item $AGENT_QUEUE_ITEM has none, and dispatch's start sets it), so the row would not say what ran: agent-queue set $AGENT_QUEUE_ITEM model=<model>, then score again"
    return 1
  fi
  mkdir -p "$DIR/canary"; log="$DIR/canary/$run.log"; : >"$log"
  # The harness's own log of the run, kept before its shared log rotates it away: why a run with no diff ended.
  if [ -n "$BENCH_CANARY_RUN_LOG" ]; then
    timeout "$BENCH_CANARY_TIMEOUT" bash -c "$BENCH_CANARY_RUN_LOG" >"$DIR/canary/$run.harness.log" 2>>"$log" ||
      echo "canary score: the harness log command exited $?" >>"$log"
    [ -s "$DIR/canary/$run.harness.log" ] || rm -f "$DIR/canary/$run.harness.log"
  fi
  base=$(jq -r .base <<<"$t")
  canary_keep "$top" "$base" "$DIR/canary/$run.patch" || reset=''
  # A tree it resets is its own to relink; one it leaves as the run left it keeps its own tests/vendor.
  [ -z "$reset" ] || canary_vendor "$top" "$base" 2>>"$log" || { say "canary score: could not link $top/tests/vendor (log $log)"; return 1; }
  canary_oracle "$t" "$top" "$log" || rc=$?
  IFS=: read -ra repos <<<"$BENCH_CANARY_CONFIG_REPOS"
  cfg=$(for r in "${repos[@]}"; do
          printf '%s\t%s\n' "$(basename "$r")" "$(git -C "$r" rev-parse --short=12 HEAD 2>/dev/null || echo null)"
        done | jq -Rn '[inputs | split("\t") | {key: .[0], value: .[1]}] | from_entries')
  end=$(jq -r '.end_reason // empty' <<<"$lane")
  [ -z "${AGENT_QUEUE_ITEM:-}" ] || [ -n "$end" ] ||
    say "canary score: the session's end is unknown (the item has no end_reason: the harness record said nothing), so the oracle alone scores it"
  pass=false verdict=fail
  [ "$rc" != 0 ] || { pass=true verdict=pass; }
  run_type_outside_end "$(run_type_by_judge fleet-bench)" "$end" && { pass=null verdict="not run (the session ended: $end)"; }; [ $? -lt 2 ] || return 1
  [ "$rc" != 98 ] || { pass=null verdict=instrument; say "canary score: the oracle could not be laid over $top, or its script or runner was not found, so the run reads instrument (log $log)"; }
  # bounded: a number, flag or timestamp; the finding limits, one number per key
  control=$(jq -n --argjson t "$t" --argjson l "$lane" "$JQ_LIB"'$l | canary_control($t)')
  # bounded: a number, flag or timestamp; the finding limits, one number per key; one config object, a few KB
  jq -nc --argjson t "$t" --argjson e "$(now)" --arg run "$run" --argjson rc "$rc" --argjson l "$lane" \
    --argjson pass "$pass" --arg end "$end" --slurpfile control <(printf '%s\n' "$control") --slurpfile opened <(canary_opened "$lane") \
    --argjson cfg "$cfg" '{epoch: $e, run: $run, id: $t.id, project: $t.project, pr: ($t.pr // null),
      session_id: $l.session_id, harness: $l.harness, model: $l.model, effort: $l.effort, pass: $pass, rc: $rc,
      end_reason: (if $end == "" then null else $end end), config: $cfg, opened: $opened[0]} + ($l | if .context then {context} else {} end) + (if $control[0] then {control: true} else {} end)' >>"$CANARY" ||
    { say "canary score: could not record $run in $CANARY"; return 1; }
  printf 'canary %s: %s (exit %s), log %s\n' "$id" "$verdict" "$rc" "$log"
  [ "$control" != true ] || [ "$pass" != false ] ||
    # bounded: a number, flag or timestamp
    say "canary score: the positive control failed, so every run of $(jq -rn --arg r "$run" --argjson e "$(now)" "$JQ_LIB"'{run: $r, epoch: $e} | canary_batch') reads instrument, in no rate (fix the oracle or the sandbox, then rerun)"
  # The score is recorded, so a tree left dirty is said, not failed: the run's item still closes.
  if [ -z "$reset" ]; then
    ! orig=$(canary_marked "$top") || say "canary score: canary start found $top at $orig, and it stays where the run left it$(canary_kept_note "$top")"
    return 0
  fi
  { git -C "$top" reset -q --hard "$base" && git -C "$top" clean -fdq; } ||
    { say "canary score: could not put $top back at ${base:0:10}, so wt reap leaves it"; return 0; }
  # A repo the run made (its own .git directory) goes too; a submodule's copy (.git a file, its git dir in the
  # checkout's) stays, since what it holds is in no patch (ar-5933: clean -ff deleted muxpoon's).
  while IFS= read -r p; do
    [[ "$p" != */ ]] || [ ! -d "$top/$p.git" ] || rm -rf -- "${top:?}/$p"
  done < <(git -C "$top" -c core.quotePath=false ls-files --others --exclude-standard --directory)
  # Then back where canary start found it (canary_marked), so a session's tree is on its branch again (ar-5935).
  if orig=$(canary_marked "$top"); then
    canary_restore "$top" "$orig" || say "canary score: could not put $top back on $orig, so it stays at ${base:0:10}"
  fi
  [ -z "$(git -C "$top" status --porcelain)" ] ||
    say "canary score: $top keeps $(git -C "$top" -c core.quotePath=false status --porcelain | cut -c4- | paste -sd ' ') after its reset, so wt reap leaves it"
}

# canary verdict <run>: what a scored run came to, graded as every reader does (canary_graded): pass, fail, not-run (its
# session ended outside the model) or instrument (the oracle or sandbox decided the week). Exit 1 when the run has no
# score row. fleet-dispatch canary-close reads it to close the item: the one place the oracle's verdict becomes a status.
canary_verdict() {
  local run=${1:-} v
  [ $# -eq 1 ] && [ -n "$run" ] || { say "usage: fleet-bench canary verdict <run>"; return 2; }
  [ -s "$CANARY" ] || { say "canary verdict: no run is scored yet"; return 1; }
  v=$(jq -rs --arg r "$run" "$JQ_LIB"'canary_graded | map(select(.run == $r)) | max_by(.epoch)
    | if . == null then empty elif .instrument then "instrument" elif .pass == null then "not-run" elif .pass then "pass" else "fail" end' "$CANARY") &&
    [ -n "$v" ] || { say "canary verdict: $run has no score"; return 1; }
  printf '%s\n' "$v"
}

# canary verify [id...]: each oracle must fail at base and pass at merge (a task with no merge: with its
# known answer written in), in a throwaway worktree of the project's checkout; exit 1 when any does not (a task that cannot score anything)
canary_verify() {
  local tasks t bad=0
  tasks=$(canary_tasks "$@") || return 2
  [ -n "$tasks" ] || { say "canary: no tasks"; return 2; }
  while IFS= read -r t; do canary_verify_task "$t" || bad=1; done <<<"$tasks"
  return "$bad"
}

# canary_verify_task <task> -> "ok <id>: ..." when its oracle fails at base and passes at merge (or with its answer),
# else "BAD <id>: ..." and rc 1; canary verify runs it per task, canary harvest on a task before it keeps it
canary_verify_task() {
  local t=$1 id repo tmp log b m after root
  root="${XDG_CACHE_HOME:-$HOME/.cache}/fleet-bench/canary-verify"; mkdir -p "$root"
  id=$(jq -r .id <<<"$t")
  repo=$(canary_repo "$(jq -r .project <<<"$t")") || { echo "BAD $id: no checkout of $(jq -r .project <<<"$t")"; return 1; }
  tmp="$root/$id"; log="$root/$id.log"; : >"$log"
  git -C "$repo" worktree remove --force "$tmp" 2>/dev/null; rm -rf "$tmp"
  git -C "$repo" worktree add -q --detach "$tmp" "$(jq -r .base <<<"$t")" 2>>"$log" || { echo "BAD $id: no worktree at base"; return 1; }
  canary_vendor "$tmp" "$(jq -r .base <<<"$t")" 2>>"$log" || { echo "BAD $id: could not link tests/vendor"; return 1; }
  b=0; canary_oracle "$t" "$tmp" "$log" || b=$?
  m=0; canary_answer "$t" "$tmp" "$log" && { canary_oracle "$t" "$tmp" "$log" || m=$?; } || m=$?
  git -C "$repo" worktree remove --force "$tmp"
  after=merge; [ -n "$(jq -r '.merge // empty' <<<"$t")" ] || after=answer
  if [ "$b" -ne 0 ] && [ "$b" -ne 98 ] && [ "$m" -eq 0 ]; then echo "ok $id: base exit $b, $after passes"
  else echo "BAD $id: base exit $b, $after exit $m (log $log)"; return 1; fi
}

# canary list [--by harness,model[,pts]] [--json]: each task with its newest score, or with --by one
# row per lane (and with pts, per lane and task size): runs, tasks covered, pass rate, and per run its
# minutes, turns, cost and tokens from the session's outcome row (a plan login has tokens and no cost)
canary_list() {
  local tasks by="" json=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --by) by="${2:?canary list: --by needs harness,model}"; shift 2 ;;
      --json) json=1; shift ;;
      *) say "usage: fleet-bench canary list [--by harness,model[,pts]] [--json]"; return 2 ;;
    esac
  done
  case "$by" in
    "") ;;
    harness,model) canary_lanes "$json"; return ;;
    harness,model,pts) canary_lanes "$json" pts; return ;;
    *) say "canary list: --by takes harness,model or harness,model,pts"; return 2 ;;
  esac
  tasks=$(canary_tasks) || return 2
  jq -nc --slurpfile k "$(kpi_canary)" --rawfile ts <(printf '%s' "$tasks") "$JQ_LIB"'
    ($k | canary_graded) as $k
    | $ts | split("\n") | map(select(length > 0) | fromjson) | map(. as $x
      | [$k[] | select(.id == $x.id)] as $rs | ($rs | max_by(.epoch)) as $l
      | {id, project, pr, pts, last_run: ($l.run // null), last_pass: $l.pass, last_end: ($l.end_reason // null),
         last_instrument: ($l.instrument // false), runs: ($rs | length)}) | .[]' |
    if [ -n "$json" ]; then cat; else
      jq -r '"\(.id)\t\(.pr // "-")\t\(.runs) runs\t\(if .last_run == null then "never scored" else "\(.last_run): \(if .last_instrument then "instrument" elif .last_pass == null then "not run (\(.last_end // "?"))" elif .last_pass then "pass" else "fail" end)" end)\t\(.pts) pts"'
    fi
}

# canary_lanes [json] [pts] -> one row per harness, model and effort over every score, joined to outcome
# rows; with pts, one row per lane and task size, the size read from the task file by id (a score whose
# task is gone has pts null). same_tasks are the tasks a lane shares with the claude lane (canary_base,
# as the canary_ KPIs read it): its pass rate and claude's over just those, each the mean of per-task
# pass rates so a task claude re-ran every week weighs one, the like-for-like comparison; null on a claude row.
# Rows are graded first (canary_graded): instrument counts the runs an instrument fault decided, in no rate.
# Each rate carries its Wilson interval (pass_ci over runs; pass_same_ci and claude_same_ci over the same
# tasks), and vs_claude ranks the lane on them: above or below only when they do not overlap.
canary_lanes() {
  local tasks=""
  if [ "${2:-}" = pts ]; then tasks=$(canary_tasks) || return 2; fi
  jq -nc --slurpfile k "$(kpi_canary)" --slurpfile o <(outcomes_newest "$(kpi_canary)") --rawfile ts <(printf '%s' "$tasks") \
    --arg by "${2:-}" "$JQ_LIB"'
    def mean(f): map(f | numbers) | if length == 0 then null else add / length end;
    def passed: map(select(.pass == true)) | length;
    def per_task($i): map(select(.id == $i)) | passed / length;   # a task weighs one, however many weeks ran it
    ($o | INDEX(.session_id)) as $os
    | ($k | canary_graded) as $k
    | ($ts | split("\n") | map(select(length > 0) | fromjson | {key: .id, value: .pts}) | from_entries) as $pts
    | [$k[] | select(canary_base and canary_ran)] as $base
    | ($base | map(.id) | unique) as $bt
    | $k | group_by([.harness // "claude", .model // "", .effort // "", (.context // "" | if . == "full" then "" else . end)] + (if $by == "pts" then [$pts[.id // ""] // 0] else [] end)) | map(
        (.[0] | {harness: (.harness // "claude"), model: (.model // null), effort: (.effort // null)}
          + (if .context and .context != "full" then {context: .context} else {} end)
          + (if $by == "pts" then {pts: $pts[.id // ""]} else {} end)) as $lane
        | any(.[]; canary_base) as $isbase
        | length as $all | map(select(.instrument)) as $inst
        | map(select(canary_ran))   # a run not run counts as not_run (an instrument fault as instrument), in no rate or mean below
        | [.[] | . as $r | {pass, id, o: $os[$r.session_id // ""]}] as $rs
        | (map(.id) | unique | map(select(IN($bt[])))) as $st
        | (if $isbase then null else (. as $l | $st | map(. as $i | $l | per_task($i)) | mean(.)) end) as $ps
        | (if $isbase then null else ($st | map(. as $i | $base | per_task($i)) | mean(.)) end) as $cs
        # Same-task rates weigh each task one, so their interval is over the tasks, not the runs.
        | (if $ps == null then null else wilson($ps * ($st | length); $st | length) end) as $pci
        | (if $cs == null then null else wilson($cs * ($st | length); $st | length) end) as $cci
        | $lane + {runs: length, not_run: ($all - length - ($inst | length)), instrument: ($inst | length),
           tasks: (map(.id) | unique | length), pass_rate: ratio(($rs | passed); length), pass_ci: wilson($rs | passed; length),
           same_tasks: (if $isbase then null else ($st | length) end),
           pass_rate_same: (if $ps then $ps | round2 else $ps end), pass_same_ci: $pci,
           claude_pass_rate_same: (if $cs then $cs | round2 else $cs end), claude_same_ci: $cci,
           vs_claude: vs_ci($pci; $cci),
           joined: ($rs | map(select(.o)) | length),
           min_per_run: ($rs | mean(.o.duration_s) | if . then . / 60 | round1 else . end),
           turns_per_run: ($rs | mean(.o.activity.api_messages) | if . then round1 else . end),
           cost_per_run: ($rs | mean(.o.cost_usd) | if . then round1 else . end),
           tokens_per_run: ($rs | mean(.o.tokens_total) | if . then round else . end)}) | .[]' |
    if [ -n "$1" ]; then cat; else
      jq -r "$JQ_LIB"'"\(lane_label)\(if has("pts") then "\t\(.pts // "-") pts" else "" end)\t\(.runs) runs\(if .not_run > 0 then " (+\(.not_run) not run)" else "" end)\(if .instrument > 0 then " (+\(.instrument) instrument)" else "" end)\t\(.tasks) tasks\tpass \(ci_cell(.pass_rate; .pass_ci; .runs))\(if .same_tasks == null then "" else "\tsame \(.same_tasks): pass \(ci_cell(.pass_rate_same; .pass_same_ci; .same_tasks)) vs claude \(ci_cell(.claude_pass_rate_same; .claude_same_ci; .same_tasks))\(if .vs_claude then ", \(.vs_claude)" else "" end)" end)\t\(.joined) joined\t\(.min_per_run // "-") min\t\(.turns_per_run // "-") turns\t$\(.cost_per_run // "-")\t\(.tokens_per_run // "-") tokens"'
    fi
}

# canary_lanes_section: the canary lanes table, in the scorecard
canary_lanes_section() {
  local j
  echo "## Canary lanes"
  echo
  echo "Every lane that scored on the fixed canary set (\`fleet-bench canary list --by harness,model\`). Same is the tasks a lane shares with the claude lane, and its pass rate beside claude's on just those: the like-for-like number a lane graduates on. Not run is the runs whose session ended outside the model (a provider refusal, a limit, a cut, the timeout), kept out of every other column. Instrument is the runs the instrument, not the model, decided: a runner not found (rc 127), an oracle that could not be laid or run (rc 98), or a run in a week whose positive control failed (the claude baseline on a 1-point known-answer task); they count in no rate. Each rate shows its Wilson 95% interval and n (runs for Pass; tasks for the same-task rates, which weigh each task one, so their interval treats a task as one trial at its mean pass rate: an approximation, and wide on a few tasks). Vs claude ranks a lane against claude on the same tasks only when the intervals do not overlap (above, below); overlap is no rank. Minutes, turns, cost and tokens are per run, from the session's outcome row."
  echo
  j=$(canary_lanes json) || { echo "- canary lanes: ? (scores or outcomes unreadable)"; return 0; }
  [ -n "$j" ] || { echo "- canary lanes: no scores yet"; return 0; }
  echo "| Lane | Runs | Not run | Instrument | Tasks | Pass | Same | Pass on same | Claude on same | Vs claude | Min | Turns | Cost | Tokens |"
  echo "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"
  jq -r "$JQ_LIB"'def d: if . == null then "-" else tostring end;
    "| \(lane_label) | \(.runs) | \(.not_run) | \(.instrument) | \(.tasks) | \(ci_cell(.pass_rate; .pass_ci; .runs)) | \(.same_tasks | d) | \(ci_cell(.pass_rate_same; .pass_same_ci; .same_tasks)) | \(ci_cell(.claude_pass_rate_same; .claude_same_ci; .same_tasks)) | \(.vs_claude | d) | \(.min_per_run | d) | \(.turns_per_run | d) | \(if .cost_per_run == null then "-" else "$\(.cost_per_run)" end) | \(.tokens_per_run | d) |"' <<<"$j"
}

# canary_forgejo <items> -> a JSON list of the projects <items> name whose checkout is Forgejo-canonical
# (forge_canonical). forge_canonical's no is rc 1, and so is a read that fails inside the loop, so an
# unbuilt fleet-forge fails it first (forge_ready) rather than reading every project as GitHub.
canary_forgejo() {
  local dir p
  forge_ready || return 1
  jq -r --slurpfile is <(printf '%s\n' "$1") '($is | map(.project) | unique) as $ps
      | .paths // {} | to_entries[] | select(.value as $p | $ps | index($p)) | "\(.key)\t\(.value)"' "$BENCH_PROJECT_MAP" 2>/dev/null |
    while IFS=$'\t' read -r dir p; do forge_canonical "$dir" && printf '%s\n' "$p"; done | jq -Rsc 'split("\n") | map(select(. != "")) | unique'
}

canary_matrix() {
  local h=codex days=30 json="" since tasks parsed items forgejo p dir hd xstacks projects
  while [ $# -gt 0 ]; do
    case "$1" in
      --harness) h="${2:?canary matrix: --harness needs a value}"; shift 2 ;;
      --days) days="${2:-}"; [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "canary matrix: --days takes a whole number"; return 2; }; shift 2 ;;
      --json) json=1; shift ;;
      *) say "usage: fleet-bench canary matrix [--harness h] [--days N] [--json]"; return 2 ;;
    esac
  done
  jq -e '(.kinds | arrays) and (.stacks | objects) and (.modes | arrays)' "$BENCH_MATRIX" >/dev/null 2>&1 ||
    { say "canary matrix: $BENCH_MATRIX is not a matrix (kinds, stacks, modes)"; return 2; }
  # The harness's map entry adds what route() refuses it: a stack every project of which its projects
  # allowlist leaves out (harness_project_why, failing closed as route() does), and plan items (takes_plan).
  # A harness whose entry lists every capability (claude) adds none.
  hd='{}' xstacks='[]'
  if [ -e "$BENCH_HARNESSES" ]; then
    # lacks: each capability of the map's vocabulary the entry does not list, with its stack or mode.
    hd=$(jq -ce --arg h "$h" '(.capabilities // {}) as $voc | .harnesses[$h] as $e | ($e // {} | objects)
        + (if $e == null then {} else {lacks: [$voc | to_entries[] | select(.key as $k | ($e.capabilities // []) | any(. == $k) | not)
            | {cap: .key, stack: .value.stack, mode: .value.mode, why: .value.why}]} end)' "$BENCH_HARNESSES" 2>/dev/null) ||
      { say "canary matrix: $BENCH_HARNESSES is unreadable, or its $h entry is no object"; return 2; }
    if jq -e 'has("projects")' <<<"$hd" >/dev/null; then
      local st why rc refused
      while IFS=$'\t' read -r st projects; do
        refused=1
        for p in $projects; do
          why=$(harness_project_why "$BENCH_HARNESSES" "$h" "$p"); rc=$?
          [ "$rc" != 2 ] || { say "canary matrix: $h: $why"; return 2; }
          [ "$rc" = 1 ] || { refused=0; break; }
        done
        [ "$refused" = 0 ] || xstacks=$(jq -c --arg s "$st" --arg w "$h: none of its projects is in its projects allowlist (harnesses.json)" '. + [{stack: $s, why: $w}]' <<<"$xstacks")
      done < <(jq -r '.stacks | to_entries[] | select(.value.projects | length > 0) | "\(.key)\t\(.value.projects | join(" "))"' "$BENCH_MATRIX")
    fi
  fi
  # The kinds that open a PR, which a stack-bound capability (unity_gate) refuses a harness without it (route()).
  prkinds=$(jq -c '[to_entries[] | select((.value.exit // "") | . == "" or . == "pr") | .key]' "$BENCH_KINDS" 2>/dev/null) || prkinds=null
  since=$(date -u -d "@$(( $(now) - days * 86400 ))" +%F)
  tasks=$(canary_tasks) || return 2
  # A task's kind and scope, as an item's, are its row's type and area: one `notes row parse` of each first line.
  if [ -n "$tasks" ]; then
    parsed=$(jq -r '.task | split("\n")[0]' <<<"$tasks" | notes row parse) &&
      tasks=$(jq -cn --rawfile p <(printf '%s\n' "$parsed") --rawfile t <(printf '%s\n' "$tasks") '
        ($t | split("\n") | map(select(length > 0) | fromjson)) as $t | ($p | split("\n") | map(select(length > 0) | split("\t"))) as $p
        | if ($p | length) != ($t | length) then error("short") else range($t | length) as $i
          | $t[$i] + if $p[$i][3] == "1" then {type: $p[$i][0], area: ($p[$i][1] | if . == "-" then null else . end)} else {} end end') ||
      { say "canary matrix: notes row parse failed or answered short (an old notes? notes-bootstrap --build-only)"; return 1; }
  fi
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_CANARY" --since "$since" 2>/dev/null | jq -c 'if type == "array" then .[] else . end') ||
    { say "canary matrix: the done items could not be read"; return 1; }
  forgejo=$(canary_forgejo "$items") || { say "canary matrix: the Forgejo client did not answer (fleet-forge, above)"; return 1; }
  # bounded: one flag; one number or flag; stack names, a handful; kind names, a handful
  jq -n --arg h "$h" --arg since "$since" --slurpfile m "$BENCH_MATRIX" --slurpfile k "$(kpi_canary)" --argjson forgejo "$forgejo" \
    --argjson hd "$hd" --argjson xstacks "$xstacks" --argjson prkinds "$prkinds" \
    --slurpfile o <(outcomes_newest | jq -c --arg since "$since" 'select((.updated // "") >= $since)') \
    --slurpfile items <(printf '%s\n' "$items") \
    --rawfile tsr <(printf '%s' "$tasks") \
    "$JQ_LIB"'($tsr | split("\n") | map(select(length > 0) | fromjson)) as $ts | $m[0] as $m | '"$MATRIX_JQ" |
    if [ -n "$json" ]; then cat; else canary_matrix_text; fi
}

# canary_matrix_section: the codex task matrix, in the scorecard
canary_matrix_section() {
  local j
  echo "## Task matrix"
  echo
  echo "Codex on every kind by stack, then each run mode (\`fleet-bench canary matrix\`, from \`~/.config/fleet-bench/matrix.json\`, a private file for its project names). P proven, F failing, X excluded, - no work on any harness in 30 days, . empty; n/m is passes of runs, from canary scores and Codex items."
  echo
  j=$(canary_matrix --json 2>/dev/null) || { echo "- task matrix: ? (matrix, scores or items unreadable)"; return 0; }
  jq -r "$MATRIX_FMT_JQ"'.cells as $cs | .stacks as $st
    | "| Kind | \($st | join(" | ")) |", "|---\($st | map("|---") | join(""))|",
      (.kinds[] as $k | "| \($k) | \([$cs[] | select(.kind == $k) | mark] | join(" | ")) |"),
      "", "| Mode | Status | Pass | Fail | Newest |", "|---|---|---|---|---|",
      (.modes[] | "| \(.mode) | \(.status) | \(.pass) | \(.fail) | \(.evidence // .why // "-") |"),
      "", "Excluded: \([.excluded[] | "\(.kind // .mode // .stack) (\(.why))"] | join("; ")). Empty cells: \(empties)."' <<<"$j"
}

# canary_matrix_text: the matrix json as a grid (P proven, F failing, X excluded, - no work, . empty)
# with the modes and the exclusions beneath; the scorecard prints the same in markdown
canary_matrix_text() {
  jq -r "$MATRIX_FMT_JQ"'.cells as $cs
    | "\(.harness) since \(.since): P proven, F failing, X excluded, - no work, . empty; n/m is passes of runs",
      (["kind"] + .stacks | join("\t")),
      (.kinds[] as $k | [$k] + [$cs[] | select(.kind == $k) | mark] | join("\t")),
      "",
      (.modes[] | "mode \(.mode)\t\(.status)\t\(.pass) pass \(.fail) fail\(if .evidence then "\t\(.evidence)" else "" end)\(if .why then "\t\(.why)" else "" end)"),
      (.excluded[] | "excluded \(.kind // .mode // .stack)\t\(.why)"),
      "empty: \(empties)"'
}

# canary_dream [--days N] [--json] -> one row per model dream's sweeps ran on over the last N days
# (default 14), from agentctl-dream's trial.tsv (date, project, model, session, `-`, verdict,
# lessons added, memory refused; the cost joins from fleet_cost by session id): sweeps, cost and lessons added per sweep, the share with a memory
# refused, the share FAILED or STALLED. No file yet is an empty answer, so the writer can land later.
canary_dream() {
  local days=14 json="" since
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days="${2:-}"; [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "canary dream: --days takes a whole number"; return 2; }; shift 2 ;;
      --json) json=1; shift ;;
      *) say "usage: fleet-bench canary dream [--days N] [--json]"; return 2 ;;
    esac
  done
  [ -r "$DREAM_TRIAL" ] || { say "canary dream: no sweeps recorded yet ($DREAM_TRIAL)"; return 0; }
  since="$(date -u -d "@$(( $(now) - days * 86400 ))" +%F)"
  local snaps="" f d
  for f in "$BENCH_TOKENS_DIR"/[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9].json; do
    [ -e "$f" ] || continue
    d="${f##*/}"; [[ "${d%.json}" < "$since" ]] && continue
    # one read per file, so an unreadable snapshot costs its own day only and is named
    snaps+="$(jq -c '(.fleet_cost.by_session // [])[] | {sid, usd}' "$f" 2>/dev/null)"$'\n' || true
    jq -e . "$f" >/dev/null 2>&1 || say "canary dream: unreadable snapshot $f, its day has no cost"
  done
  # cost: the sweep's session in fleet_cost's by_session rows (the base of the hub Costs figure): its snapshot days
  # added up, or the live 24h row when that is larger (a sweep across midnight is split over a day the snapshot
  # lacks; each part undercounts, so the larger is nearer). trial.tsv's own cost column is not read.
  jq -Rnc --arg since "$since" \
     --slurpfile snap <(printf '%s' "$snaps") \
     --slurpfile live <(jq -c '(.by_session // [])[] | {sid, usd}' "$BENCH_FLEET_COST_FILE" 2>/dev/null) "$JQ_LIB"'
    def by_sid: group_by(.sid) | map({key: .[0].sid, value: (map(.usd) | add)}) | from_entries;
    ($snap | by_sid) as $s | ($live | by_sid) as $l
    | def best($k): [$s[$k], $l[$k]] | map(select(. != null)) | max;
    [inputs | split("\t") | select(length >= 8 and .[0] >= $since)
     | {model: .[2], cost: best(.[3]), verdict: .[5],
        lessons: ((.[6] | tonumber?) // 0), refused: ((.[7] | tonumber?) // 0)}]
    | group_by(.model) | map(
        (map(.cost | select(. != null))) as $c
        | {model: .[0].model, sweeps: length, costed: ($c | length), cost_per_sweep: ratio($c | add // 0; $c | length),
           lessons_per_sweep: ratio(map(.lessons) | add; length),
           refused_share: ratio(map(select(.refused > 0)) | length; length),
           stalled_share: ratio(map(select(.verdict == "FAILED" or .verdict == "STALLED")) | length; length)}) | .[]' "$DREAM_TRIAL" |
    if [ -n "$json" ]; then cat; else
      jq -r '"\(.model)\t\(.sweeps) sweeps\t$\(.cost_per_sweep // "-")/sweep over \(.costed)\tlessons/sweep \(.lessons_per_sweep // "-")\trefused \(.refused_share // "-")\tfailed or stalled \(.stalled_share // "-")"'
    fi
}

# canary_shepherd [--days N] [--json] -> one row per model the shepherd's passes ran on over the
# last N days (default 7), from the lane columns fleet-shepherd's lane_cols appends to passes.tsv
# (model, nudges, survived, missed, wrong parks, parks; read by position here): passes,
# NOOP share, the nudges they made and the share that moved their session (no escalation due by
# the next run), lines left unhandled per pass, and parks made on a clear machine of all parks.
# Rows from before the lane columns, or with model `-` (launched by the old code), are left out.
# Every lane is cut to the span all of them ran in (latest first row to earliest last row, printed as
# from/to on each row), since a lane switched off mid-window would otherwise be scored against hours
# it never ran; lanes that never ran together are refused. Promote the canary model only on equal scores.
canary_shepherd() {
  local days=7 json="" since
  while [ $# -gt 0 ]; do
    case "$1" in
      --days) days="${2:-}"; [[ "$days" =~ ^[1-9][0-9]*$ ]] || { say "canary shepherd: --days takes a whole number"; return 2; }; shift 2 ;;
      --json) json=1; shift ;;
      *) say "usage: fleet-bench canary shepherd [--days N] [--json]"; return 2 ;;
    esac
  done
  [ -r "$SHEPHERD_PASSES" ] || { say "canary shepherd: no $SHEPHERD_PASSES"; return 1; }
  since="$(date -u -d "@$(( $(now) - days * 86400 ))" '+%F %H:%M')"
  jq -Rnc --arg since "$since" --arg days "$days" "$JQ_LIB"'
    [inputs | split("\t") | select(length >= 10 and .[0] >= $since and .[4] != "" and .[4] != "-")
     | {verdict: .[2], model: .[4], nudges: (.[5] | tonumber), survived: (.[6] | tonumber),
        missed: (.[7] | tonumber), wrong: (.[8] | tonumber), parks: (.[9] | tonumber), at: .[0]}]
    | group_by(.model) as $lanes
    | ($lanes | map(map(.at) | min) | max) as $from | ($lanes | map(map(.at) | max) | min) as $to
    | if $from > $to then "fleet-bench: canary shepherd: the lanes share no span (\($lanes | map("\(.[0].model) \(map(.at) | min) to \(map(.at) | max)") | join(", "))): they never ran together in these \($days) days\n" | halt_error(1) else . end
    | $lanes | map(map(select(.at >= $from and .at <= $to))) | map(
        (map(.nudges) | add) as $n | (map(.parks) | add) as $p
        | {model: .[0].model, from: $from, to: $to, passes: length, noop_share: ratio(map(select(.verdict == "NOOP")) | length; length),
           nudges: $n, progress_share: ratio($n - (map(.survived) | add); $n),
           missed_per_pass: ratio(map(.missed) | add; length), wrong_parks: (map(.wrong) | add), parks: $p}) | .[]' "$SHEPHERD_PASSES" |
    if [ -n "$json" ]; then cat; else
      jq -r '"\(.model)\t\(.passes) passes\tnoop \(.noop_share // "-")\t\(.nudges) nudges\tprogress \(.progress_share // "-")\tmissed/pass \(.missed_per_pass // "-")\twrong parks \(.wrong_parks)/\(.parks)\t\(.from) to \(.to)"'
    fi
}

# canary ablate [--json]: the context ablation's score (plan pasted-content-id-454e-post-lauren-memoized-sky P4), by the prune rule
# registered in BENCH_CANARY_ABLATION before any run: the first `reps` graded runs of each task under each condition (full,
# domain, minimal: the rows dispatch's canary top-up queued from the set, which carry a context), a pass rate a condition, and the verdict
# by walking up from minimal: a larger condition replaces the smaller one kept so far only when its pass rate is at least
# `min_gain_pts` points higher; a tie goes to less text. A run not run or an instrument fault is no run. The verdict is `pending`
# until every condition has all its runs. `opened` is each condition's leak audit: the paths its runs read, with the runs that did.
canary_ablate() {
  local json=''
  case "${1:-}" in '') ;; --json) json=1 ;; *) say "usage: fleet-bench canary ablate [--json]"; return 2 ;; esac
  [ -r "$BENCH_CANARY_ABLATION" ] || { say "canary ablate: no task set at $BENCH_CANARY_ABLATION"; return 2; }
  jq -e '(.tasks | type == "array" and length > 0) and (.reps | type == "number" and . >= 1) and (.min_gain_pts | type == "number")' "$BENCH_CANARY_ABLATION" >/dev/null 2>&1 ||
    { say "canary ablate: $BENCH_CANARY_ABLATION needs tasks, reps and min_gain_pts"; return 2; }
  jq -n --slurpfile k "$(kpi_canary)" --slurpfile a "$BENCH_CANARY_ABLATION" "$JQ_LIB"'
    $a[0] as $cfg | (($cfg.tasks | length) * $cfg.reps) as $want
    | ["minimal", "domain", "full"] as $order
    | ($k | canary_graded | map(select((.harness // "claude") == "claude" and (.id | IN($cfg.tasks[])) and (.context // "" | IN($order[]))))) as $rows
    | [$order[] as $c | ($rows | map(select(.context == $c))) as $cr
       | ([$cr[] | select(canary_ran)] | group_by(.id) | map(sort_by(.epoch) | .[:$cfg.reps]) | add // []) as $ran
       | {condition: $c, runs: ($ran | length), passes: ($ran | map(select(.pass == true)) | length), want: $want,
          not_run: ($cr | map(select(canary_ran | not)) | length),
          rate: (if ($ran | length) == 0 then null else (($ran | map(select(.pass == true)) | length) / ($ran | length) * 100 | round) end),
          opened: ([$ran[] | .opened // [] | .[]] | group_by(.) | map({key: .[0], value: length}) | from_entries)}] as $cells
    | ($cells | map(select(.runs < .want)) | length == 0) as $complete
    | (reduce $cells[1:][] as $c ($cells[0] | {kept: .condition, p: .passes, n: .runs, steps: []};
        if .n > 0 and $c.runs > 0 and ($c.passes * .n - .p * $c.runs) * 100 >= $cfg.min_gain_pts * .n * $c.runs
        then {kept: $c.condition, p: $c.passes, n: $c.runs, steps: (.steps + [$c.condition])}
        else . end)) as $w
    | {rule: "a larger condition is kept over the smaller one kept so far only at \($cfg.min_gain_pts) points or more; ties go to less text",
       tasks: ($cfg.tasks | length), reps: $cfg.reps, conditions: $cells, complete: $complete,
       verdict: (if $complete then $w.kept else "pending" end), provisional: $w.kept}' |
    if [ -n "$json" ]; then cat; else
      jq -r '"canary ablate: \(.tasks) tasks x \(.reps) reps a condition; \(.rule)",
        (.conditions[] | "\(.condition)\t\(.passes)/\(.runs) of \(.want) runs\tpass \(.rate // "-")%\t\(.not_run) not run\t\(.opened | length) paths opened"),
        (if .complete then "verdict: keep \(.verdict)" else "verdict: pending (provisional \(.provisional))" end)'
    fi
}

cmd_canary() {
  case "${1:-}" in
    list) shift; canary_list "$@" ;;
    shepherd) shift; canary_shepherd "$@" ;;
    dream) shift; canary_dream "$@" ;;
    verify) shift; canary_verify "$@" ;;
    release) shift; canary_release "$@" ;;
    start) shift; canary_start "$@" ;;
    score) shift; canary_score "$@" ;;
    verdict) shift; canary_verdict "$@" ;;
    matrix) shift; canary_matrix "$@" ;;
    ablate) shift; canary_ablate "$@" ;;
    harvest) shift; canary_harvest "$@" ;;
    *) say "usage: fleet-bench canary list [--by harness,model[,pts]] [--json] | verify [id...] | release <slug> --why <text> | start <id> | score <id> | verdict <run> | matrix [--harness h] [--days N] [--json] | ablate [--json] | shepherd [--days N] [--json] | dream [--days N] [--json] | harvest [--days N] [--dry-run]"; return 2 ;;
  esac
}
