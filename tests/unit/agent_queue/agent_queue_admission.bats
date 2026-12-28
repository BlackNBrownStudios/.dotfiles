#!/usr/bin/env bats
# Only the board fills the queue: agent-queue's pull signals (fleet src/queue/add.rs `pulls`, plus the land step in addrun.rs;
# each a row of admission.json), its Caller::hand and lib/caller.sh's caller_pull, caller_start and caller_land decide
# which adds may go in (the caller's kind is derived by agent-panel caller, never claimed in an env var), and every other
# add files a board row and exits 5. Three things depend on that rule and drift from it silently, so this file pins each:
#   (a) every script that calls `agent-queue add` is one the rule admits (--running, a tool that runs under
#       fleet-dispatch or agent-land so its kind is the board's own pull, the human) or one that handles exit 5. A new
#       caller that does neither reads its add as failed, or as an item that never exists.
#   (b) the conditions in those places are the COND table below, and QUEUE.md's
#       "Admission" "May add" bullet names each of them (QUEUE.md is private: skipped without it).
#   (c) skill-drift's ADMIT check names the conditions it can decide statically.
# Each check takes its files or roots as arguments, so the negative controls run it on a planted copy.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/private'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  AQ="$REPO_ROOT/.local/src/fleet/src/queue/add.rs"
  AQ_RUN="$REPO_ROOT/.local/src/fleet/src/queue/addrun.rs"
  CLIB="$REPO_ROOT/.local/lib/caller.sh"
  DRIFT="$REPO_ROOT/.local/src/fleet/src/skill_drift/statics.rs"  # check_admit lives in this module
  PRIVATE="${DOTFILES_PRIVATE:-$HOME/.dotfiles-private}"
  QDOC="$PRIVATE/.config/agentctl/QUEUE.md"
}


# --- (a) callers ----------------------------------------------------------------

# How far below the call its exit-5 handling may sit: the call often spans a few continuation lines.
HELD_SPAN=12
# Exit-5 handling: an rc test, a case arm, or a parse of the `held <slug> -> <board>:<id>` line.
HELD_RE='-eq "?5"?|-eq "?\$AQ_EX_HELD"?|^[[:space:]]*5\)|\^held '

# The callers the code cannot classify by itself. <file>|<fixed string on the call line>|<class>|<proof>|<why>
#   pull   <proof> is <file>:<fixed string>, the call in a fleet-dispatch or agent-land tool that runs this one (the process
#          tree puts that tool above it, so agent-panel caller reads kind dispatch or land)
#   human  <proof> is a string the call line must not hold: with no --from the add is the human's
KNOWN=(
  'canary-queue.sh|$BENCH_CANARY_QUEUE_CMD add|pull|fleet-dispatch:fleet-triage canary queue --max|dispatch tops the canaries up as its own pull'
  'agent-propose|"agent-queue", "add"|human|--from|run by the human accepting a proposal (hub, agent-propose accept)'
)

# calls <root> -> "<file>\t<line>\t<text>" for each line under <root>/.local/bin, or in a split tool's folder
# (<root>/.local/src/<tool>/<tool> and its lib/; grep -r skips the bin symlink), that runs an add: the
# command at the start of a line, after $( or |, after env assignments, or as a JSON argv. Prose
# naming it (a die message, a brief) and agent-queue itself are not callers.
calls() {
  local d="$1/.local/bin" ds=("$1/.local/bin") l
  [ -d "$d" ] || return 0
  for l in "$1"/.local/src/*/lib; do [ -d "$l" ] && ds+=("$l" "${l%/lib}/$(basename "${l%/lib}")"); done
  grep -rnE '(^[[:space:]]*|\$\(|\|[[:space:]]*|[A-Z_]+=[^[:space:]]+[[:space:]]+)agent-queue add|"agent-queue", *"add"|\$[A-Z_]*QUEUE_CMD add' "${ds[@]}" 2>/dev/null \
    | grep -vE '^[^:]+:[0-9]+:[[:space:]]*#' \
    | sed -E 's/^([^:]+):([0-9]+):/\1\t\2\t/' \
    | awk -F'\t' '$1 !~ /\/agent-queue$/'
}

# classify <root> <file> <line> <text> -> the class, or nothing when it has none
classify() {
  local root="$1" f="$2" n="$3" text="$4" e kf ks kc kp base
  base="$(basename "$f")"
  case "$text" in *--running*) echo running; return ;; esac
  case "$f" in */.local/src/fleet-dispatch/*) echo pull; return ;; esac
  grep -qE -- "$HELD_RE" <<<"$(sed -n "$n,$((n + HELD_SPAN))p" "$f")" && { echo held; return; }
  for e in "${KNOWN[@]}"; do
    IFS='|' read -r kf ks kc kp _ <<<"$e"
    [ "$kf" = "$base" ] && [[ "$text" == *"$ks"* ]] || continue
    case "$kc" in
      pull) grep -qF -- "${kp#*:}" <<<"$(cat "$root/.local/bin/${kp%%:*}" "$root/.local/src/${kp%%:*}"/lib/*.sh 2>/dev/null)" && echo pull ;;
      human) [[ "$text" != *"$kp"* ]] && echo human ;;
    esac
    return
  done
}

check_callers() { # <root>...
  local root f n text bad=0 seen=0
  for root in "$@"; do
    while IFS=$'\t' read -r f n text; do
      seen=$((seen + 1))
      [ -n "$(classify "$root" "$f" "$n" "$text")" ] && continue
      echo "${f#"$root/"}:$n: an agent-queue add that is neither --running, a fleet-dispatch or agent-land tool's own, the human, nor handles exit 5 (QUEUE.md \"Admission\"); handle 5 or add it to KNOWN"
      bad=1
    done < <(calls "$root")
  done
  [ "$seen" -gt 0 ] || { echo "no agent-queue add callers found under $*"; return 1; }
  return "$bad"
}

@test "every agent-queue add caller is admitted or handles exit 5" {
  run check_callers "$REPO_ROOT"
  assert_success
  if has_private; then
    run calls "$PRIVATE"
    [ -z "$output" ] || { run check_callers "$PRIVATE"; assert_success; }
  else
    echo "# private: $PRIVATE is not a checkout, its callers unchecked" >&3
  fi
}

@test "every KNOWN entry still names a call line" {
  local e kf ks
  for e in "${KNOWN[@]}"; do
    IFS='|' read -r kf ks _ <<<"$e"
    grep -qF -- "$ks" <<<"$(calls "$REPO_ROOT" | awk -F'\t' -v f="$kf" '$1 ~ ("/" f "$")')" || { echo "KNOWN $kf: no call holds $ks"; return 1; }
  done
}

@test "negative control: a planted caller that ignores exit 5 fails, one that handles it passes" {
  local root="$BATS_TEST_TMPDIR/root"
  mkdir -p "$root/.local/bin"
  printf '%s\n' '#!/bin/sh' 'out=$(agent-queue add --project p --from auto:x "t")' 'echo "$out"' > "$root/.local/bin/filer"
  run check_callers "$root"
  assert_failure
  assert_output --partial '.local/bin/filer:2: an agent-queue add'
  printf '%s\n' '#!/bin/sh' 'out=$(agent-queue add --project p --from auto:x "t")' 'rc=$?; [ "$rc" -eq 5 ] && echo held' > "$root/.local/bin/filer"
  run check_callers "$root"
  assert_success
}

@test "negative control: a pull caller whose fleet-dispatch call is gone fails" {
  local root="$BATS_TEST_TMPDIR/root"
  mkdir -p "$root/.local/bin" "$root/.local/src/fleet-dispatch/lib" "$root/.local/src/fleet-triage/lib"
  cp "$REPO_ROOT/.local/src/fleet-triage/lib/canary-queue.sh" "$root/.local/src/fleet-triage/lib/"
  cp "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch" "$root/.local/src/fleet-dispatch/"
  for f in "$REPO_ROOT"/.local/src/fleet-dispatch/lib/*.sh; do
    sed 's/fleet-triage canary queue --max/fleet-triage canary gone --max/' "$f" > "$root/.local/src/fleet-dispatch/lib/${f##*/}"
  done
  run check_callers "$root"
  assert_failure
  assert_output --partial '.local/src/fleet-triage/lib/canary-queue.sh:'
}

# --- (b) and (c): pull_ok and the caller predicates against QUEUE.md and ADMIT ------------------

# <function>;<condition as the code writes it (pull_ok: a `pulls` signal's test; land_step: addrun.rs's signal list)>;<phrase QUEUE.md's "May add" names it by, - none>;<string skill-drift's check_admit decides it by, - when ADMIT cannot>
# `;` separates because a case arm (`in hand | resume)`) holds a `|`.
COND=(
  'pull_ok;a.running;`--running`;--running'
  'pull_ok;caller.kind == "dispatch";-;-'
  'pull_ok;caller.land();-;-'
  'pull_ok;caller.start();the board'"'"'s own pull;-'
  'pull_ok;caller.hand(&a.from, a.from_given);and the human;-'
  'pull_ok;!phase.plan.is_empty();a plan'"'"'s phases;--plan'
  'land_step;&["land-step"];`land_step`;-'
  'caller_pull;[ "$CALLER_KIND" = dispatch ];kind `dispatch`;-'
  'caller_pull;caller_land;-;-'
  'caller_pull;caller_start;-;-'
  'caller_start;[ "$CALLER_KIND" = human ];kind `human`;-'
  'caller_start;[ "$CALLER_TOOL" = fleet-dispatch ];tool `fleet-dispatch`;-'
  'caller_land;[ "$CALLER_KIND" = land ];kind `land`;-'
  'caller_land;[ "$CALLER_KIND" = human ];-;-'
  'caller_land;[ "$CALLER_TOOL" = agent-land ];tool `agent-land`;-'
  'hand;self.human();-;-'
  'hand;!from_given;no `--from`;--from'
  'hand;from == "human";other than `human`;"human"'
)

# fn_body <file> <function> -> its lines, from `name() {` to the first unindented `}`, or the one line
fn_body() {
  awk -v f="$2" 'index($0, f "() {") == 1 {on = 1} on {print} on && (/^}/ || /; }$/) {exit}' "$1"
}

# rs_fn_body <file.rs> <function> -> its lines, from `pub(super) fn name(` to the first unindented `}`
rs_fn_body() {
  awk -v f="$2" 'index($0, "pub(super) fn " f "(") == 1 {on = 1} on {print} on && /^}/ {exit}' "$1"
}

# conds <add.rs> -> "<function>;<condition>" for each test: the `(<test>, "<signal>")` rows of `pulls` in add.rs, the
# signal list addrun.rs asks for the land step ($AQ_RUN), each `&&` or `||` term of add.rs's Caller::hand, and each
# `[ ... ]` or call of another caller predicate in caller_pull, caller_start and caller_land (lib/caller.sh, $CLIB)
conds() {
  local fn
  {
  awk '/^pub\(super\) fn pulls\(/ {on = 1} on {print} on && /^}/ {exit}' "$1" |
    sed -nE 's/^[[:space:]]*\((.+), "[a-z-]+"\),$/pull_ok;\1/p'
  grep -oE '&\["land-step"\]' "$AQ_RUN" | sed 's/^/land_step;/'
  # one term a line, then the parens a split left unmatched trimmed: `(!a || b)` reads `!a` and `b`
  awk '/^    fn hand\(/ {on = 1; next} on && /^    }/ {exit} on' "$1" | sed -E 's/^ +//; s/ (&&|\|\|) /\n/g' |
    awk '{o = gsub(/\(/, "("); c = gsub(/\)/, ")"); while (o > c && sub(/^\(/, "")) o--; while (c > o && sub(/\)$/, "")) c--; print "hand;" $0}'
  for fn in caller_pull caller_start caller_land; do
    fn_body "$CLIB" "$fn" | grep -vE '^[[:space:]]*#' | sed -E 's/^[a-z_]+\(\) \{//' |
      grep -oE '\[ [^]]+ \]|caller_is [a-z]+|caller_(pull|start|land)' | sed -E "s/^/$fn;/"
  done
  } | sort -u
}

check_conds() { # <add.rs>
  diff <(printf '%s\n' "${COND[@]}" | cut -d';' -f1-2 | sort -u) <(conds "$1") ||
    { echo "COND (<) and pulls/caller_* (>) differ: update QUEUE.md \"Admission\" and skill-drift's check_admit, then COND"; return 1; }
}

# may_add <QUEUE.md> -> the "May add" bullet of its ## Admission section
may_add() { awk '/^## /{on = ($0 == "## Admission")} on && /^- May add:/' "$1"; }

check_doc() { # <QUEUE.md>
  local e fn c p bullet bad=0
  bullet="$(may_add "$1")"
  [ -n "$bullet" ] || { echo "no \"- May add:\" bullet under ## Admission in $1"; return 1; }
  for e in "${COND[@]}"; do
    IFS=';' read -r fn c p _ <<<"$e"
    [ "$p" = - ] || [[ "$bullet" == *"$p"* ]] || { echo "May add does not name $p ($fn: $c)"; bad=1; }
  done
  return "$bad"
}

check_admit_names() { # <statics.rs>
  local e fn c t body bad=0
  body="$(rs_fn_body "$1" check_admit)"
  [ -n "$body" ] || { echo "$1 has no check_admit"; return 1; }
  for e in "${COND[@]}"; do
    IFS=';' read -r fn c _ t <<<"$e"
    [ "$t" = - ] || [[ "$body" == *"$t"* ]] || { echo "check_admit does not decide by $t ($fn: $c)"; bad=1; }
  done
  return "$bad"
}

@test "pull_ok and the caller predicates test exactly the COND conditions" {
  run check_conds "$AQ"
  assert_success
}

@test "QUEUE.md Admission's May add names every condition" {
  has_private || skip "private: $PRIVATE is not a checkout, QUEUE.md unchecked"
  run check_doc "$QDOC"
  assert_success
}

@test "skill-drift's ADMIT decides by every condition it can" {
  run check_admit_names "$DRIFT"
  assert_success
}

@test "negative control: a new pull signal fails the pin" {
  sed 's/^\( *\)(a\.running, "running"),$/&\n\1(a.canary, "canary"),/' "$AQ" > "$BATS_TEST_TMPDIR/aq"
  run check_conds "$BATS_TEST_TMPDIR/aq"
  assert_failure
  assert_output --partial '> pull_ok;a.canary'
}

@test "negative control: a May add bullet that drops a condition fails" {
  printf '%s\n' '## Admission' '' '- May add: `--running`, the board'"'"'s own pull (kind `dispatch`, kind `land`, kind `human` with tool `fleet-dispatch` or tool `agent-land`), a queue item'"'"'s landing of an open PR (`land_step`), a plan'"'"'s phases and the human: no `--from` other than `human`.' '## Next' > "$BATS_TEST_TMPDIR/q.md"
  run check_doc "$BATS_TEST_TMPDIR/q.md"
  assert_success
  sed -i 's/ no `--from` other than `human`//; s/kind `land`, //' "$BATS_TEST_TMPDIR/q.md"
  run check_doc "$BATS_TEST_TMPDIR/q.md"
  assert_failure
  assert_output --partial 'May add does not name kind `land` (caller_land: [ "$CALLER_KIND" = land ])'
}

@test "negative control: an ADMIT that stops reading --running fails" {
  sed '/^pub(super) fn check_admit(/,/^}/ s/--running/--RUN/g' "$DRIFT" > "$BATS_TEST_TMPDIR/drift"
  run check_admit_names "$BATS_TEST_TMPDIR/drift"
  assert_failure
  assert_output --partial 'check_admit does not decide by --running'
}
