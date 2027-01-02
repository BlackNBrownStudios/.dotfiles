#!/usr/bin/env bash
# The lint gate. Single entry point for `make -C tests lint` and CI, so both
# enforce exactly the same thing -- a gate that differs between local and CI gets
# ignored the first time it disagrees.
#
# THE RATCHET
# -----------
# SEVERITY starts at the strictest level that is green across the whole tree, and moves one
# notch down as findings get fixed:  error -> warning -> info -> style.  That is a one-line
# diff per step, with no baseline file to maintain and no stale suppressions to rot.
#
# Do NOT jump straight to `style`. This repo has ~235 shell scripts written before any
# linting existed, so a big-bang change produces a permanently red check that everyone
# learns to ignore.
#
# Re-measured 2026-08-09 over 235 files (shellcheck 0.11.0), after lint-files.sh started
# selecting by SHEBANG as well as by extension. The previous measurement said 134 files and
# was taken over a list that structurally could not contain an extensionless script - i.e.
# almost everything in .local/bin/. See the header of lint-files.sh.
#   error    0     <- the gate
#   warning  400
#   info     141
#   style    9
# Re-measure before each notch down:
#   docker run --rm -v "$PWD:/work" -w /work <img> sh -c 'tests/lint-files.sh | xargs -n 25 shellcheck -x'
#
# This flag CANNOT live in .shellcheckrc: `severity=` is not a supported directive there and
# is silently ignored. See the comment at the top of .shellcheckrc.
SEVERITY="${SHELLCHECK_SEVERITY:-error}"
# The binary; a test points LINT_SHELLCHECK_BIN at a missing path. LINT_REQUIRE_SHELLCHECK=1 makes a missing one a failure.
SHELLCHECK="${LINT_SHELLCHECK_BIN:-shellcheck}"
# Files per shellcheck process. One process over all of them held every parse in memory and reached 3.9 GB
# (ar-6186, run 45703442737), so the peak is one batch's times the jobs at once.
SHELLCHECK_BATCH=10

# No `-e`: this script reports on several tools and accumulates rc, so an individual failure
# must not abort it. That makes the explicit `|| exit` on cd load-bearing (SC2164).
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

# `lint.sh --only [file...]` checks just those shell files (.githooks/pre-push passes the ones a push
# changes); `lint.sh --changed` checks the listed shell files the branch changes against its merge base
# with origin/main, committed, staged or not (a file git does not track is not listed). Under --changed the rules
# that judge each file on its own text (pipe-readers' bats files, bare-sleep, redirect-order) read only the changed
# files too, as an unchanged file reads as main had it, which the whole-tree run held clean; every rule that reads
# across files still runs whole (ar-12203). No argument is the whole tree, CI's run: 630 files took 249 CPU-s on one core
# (2026-12-05), and a session iterating on a change needs only its own files (ar-7708). Any other
# argument is refused: a bare file list once linted the whole tree with nothing said. `lint.sh --base` prints
# the base the counting rules (5 on) hold a change to, and exits.
usage() { echo "usage: tests/lint.sh [--only <file>... | --changed | --base]" >&2; exit 2; }
# lint_base -> that base: LINT_BASE, else on a pull_request run the PR merge commit's first parent (the base
# tip), else the merge base with origin/main; nothing when there is none (a merge queue run's shallow checkout).
# Only the event says HEAD is GitHub's PR merge: a branch that merged origin/main has a second parent too,
# and its first is the old branch head, which blamed main's lines on the branch (#6770, ar-11536).
lint_base() {
  if [ -n "${LINT_BASE:-}" ]; then
    echo "$LINT_BASE"
  elif [ "${GITHUB_EVENT_NAME:-}" = pull_request ] && git rev-parse -q --verify HEAD^2 >/dev/null; then
    git rev-parse HEAD^1
  else
    git merge-base HEAD origin/main 2>/dev/null || true
  fi
}
SCOPED=0 CHANGED=()
case "${1-}" in
  --base)
    [ "$#" -eq 1 ] || usage
    lint_base
    exit 0
    ;;
  --only)
    shift
    FILES=("$@")
    ;;
  --changed)
    [ "$#" -eq 1 ] || usage
    base=$(git merge-base HEAD origin/main) || { echo "lint: no merge base with origin/main (git fetch origin)" >&2; exit 1; }
    listed=$(tests/lint-files.sh) || exit 1
    # A diff against a commit reads the working tree, so it holds committed, staged and unstaged changes.
    # quotePath off: lint-files.sh prints raw paths, and a quoted one would never match.
    # SCOPED, not CHANGED's being set: bash reads an empty array as unset, which would scan the whole tree.
    SCOPED=1
    mapfile -t CHANGED < <(git -c core.quotePath=false diff --name-only "$base" | sort -u)
    mapfile -t FILES < <(comm -12 <(printf '%s\n' "${CHANGED[@]}") <(sort -u <<<"$listed"))
    echo "lint: --changed names ${#FILES[@]} shell file(s) against $(git rev-parse --short "$base")"
    mapfile -t untracked < <(git -c core.quotePath=false ls-files --others --exclude-standard)
    [ "${#untracked[@]}" -eq 0 ] || { echo "lint: not checked, git does not track them (git add to include):"; printf '  %s\n' "${untracked[@]}"; }
    ;;
  '')
    mapfile -t FILES < <(tests/lint-files.sh)
    # An empty list is a BROKEN GATE, not a clean tree - this repo has ~235 shell scripts, so
    # zero can only mean lint-files.sh could not enumerate them. Exiting 0 here would report
    # "clean" having checked nothing.
    [ "${#FILES[@]}" -gt 0 ] || {
      echo "lint: refusing to pass - the file list came back EMPTY (see lint-files.sh)" >&2
      exit 1
    }
    ;;
  *) usage ;;
esac

# scope_bats: the bats files a per-file rule reads, NUL-separated: the changed ones under --changed (SCOPED=1), else all.
scope_bats() {
  if [ "$SCOPED" = 1 ]; then
    local f
    for f in "${CHANGED[@]}"; do
      case $f in tests/vendor/*) ;; tests/*.bats) [ ! -f "$f" ] || printf '%s\0' "$f" ;; esac
    done
  else
    find tests -name '*.bats' -not -path 'tests/vendor/*' -print0 | sort -z
  fi
}

# ── the pool ─────────────────────────────────────────────────────────────────
# Every rule and every shellcheck batch is one job, as many at once as this run has CPUs (tests/cpus.sh). A job's
# output is held and printed whole, in the order the jobs are listed at the end of this file, so two runs over one
# tree print the same report. A rule is a function that sets rc=1 on a finding, or calls unchecked; its scratch goes under $T.
JOBS=$(tests/cpus.sh) || { echo "lint: tests/cpus.sh did not say how many jobs to run" >&2; exit 1; }
T=$(mktemp -d) || exit 1
trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$T"' EXIT
trap 'exit 143' TERM INT
rc=0 busy=0
names=() ran=() skipped=() pids=()

# At LINT_DEADLINE the clock ends each rule still running, so one that stalls reads "did not finish" beside every
# other rule's report, where the job timeout would cancel the run with nothing printed. A shellcheck batch has its own
# stop (shellcheck_batch). A read that times out, not a sleep: it leaves no child behind when the trap ends it.
end_stalled_rules() {
  local f
  read -rt "$1" _ <> <(:)
  for f in "$T"/*.pid; do [ -e "${f%.pid}.rc" ] || kill "$(<"$f")"; done 2>/dev/null
}
clock_s=$((${LINT_DEADLINE:-0} - $(date +%s)))
[ "$clock_s" -le 0 ] || end_stalled_rules "$clock_s" &

# unchecked <why>: the rule could not check; the summary names it, since a skipped gate is not a passing one.
unchecked() { echo "$name: $1 (skipped)"; : >"$T/$name.skip"; }

# job <name> <command...>: run it in the background once a slot is free. Its .rc file is written last, so a job
# that was killed has none and fails the run.
job() {
  local name=$1
  shift
  names+=("$name")
  if [ "$busy" -ge "$JOBS" ]; then wait -n; busy=$((busy - 1)); fi
  # Past the deadline nothing ends a rule, so it does not start: it reads "did not finish" like one the clock ended.
  # Keyed on LINT_DEADLINE, not clock_s: a run that starts past it starts no rule, so the clock is never needed.
  if [ -n "${LINT_DEADLINE:-}" ] && [ "$(date +%s)" -ge "$LINT_DEADLINE" ]; then : >"$T/$name.out" 2>"$T/$name.err"; return; fi
  busy=$((busy + 1))
  (rc=0; case $name in shellcheck-*) ;; *) echo "$BASHPID" >"$T/$name.pid" ;; esac; "$@"; echo "$rc" >"$T/$name.rc") >"$T/$name.out" 2>"$T/$name.err" &
  pids+=($!)
}

# rules <name...>: a job per rule, rule_<name> with - as _.
rules() {
  local r
  for r; do job "$r" "rule_${r//-/_}"; done
}

# py_rules <name...>: the rules whose match is a Python program.
py_rules() {
  local r
  if command -v python3 >/dev/null 2>&1; then rules "$@"; return; fi
  for r; do job "$r" unchecked "python3 NOT INSTALLED"; done
}

# The base the counting rules (5 on) read: lint_base's.
pd_base=$(lint_base)

# ── house rules ──────────────────────────────────────────────────────────────
# Repo-specific rules shellcheck cannot express. They need no shellcheck, so a host without it still runs them.

# RULE 1: a test may not re-parse a subject out of its source file.
#
#   eval "$(sed -n '/^fn()/,/^}/p' some-script.sh)"
#
# This transplants a function WITHOUT its program: no sourced libraries, no
# module-level variables, none of its sibling helpers. wave_session.bats extracted
# five functions this way and they lost both AGENT_PLANS_DIR and the awk source
# string _BOARD_STAGE_AWK -- so the tests exercised a shape the shipped program
# never runs in. It also makes the file's TEXT LAYOUT a test dependency: the range
# ends at the first column-0 `}`, so an embedded awk program silently truncates the
# extraction mid-function.
#
# The fix is always the same and always cheaper: give the script a
# `[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0` guard and source it.
rule_sed_subjects() {
  if hits=$(grep -rn 'eval .*\$(sed -n' tests/ --include='*.bats' --include='*.bash' 2>/dev/null); then
    echo "house-rules: FAILED - a test re-parses a subject out of its source file:" >&2
    printf '%s\n' "$hits" | sed 's/^/  /' >&2
    echo "  Add a source guard to the subject and source it instead. See tests/lint.sh." >&2
    rc=1
  else
    echo "house-rules: no sed-extracted subjects"
  fi
}

# RULE 2: every tmux script carries the source guard, so rule 1 always has an out.
# A script without one cannot be sourced by a test at all -- running it executes its
# verb dispatch, which for most of these means `usage; exit 2`. That is why the
# extraction pattern got invented in the first place.
rule_source_guards() {
  missing=()
  for f in .local/src/tmux/*.sh; do
    [ -f "$f" ] || continue
    grep -q 'BASH_SOURCE\[0\]' "$f" || missing+=("$f")
  done
  # Same empty-list reasoning as FILES above: zero files checked means the glob broke,
  # not that the tree is clean.
  if [ ! -f .local/src/tmux/editor.sh ]; then
    echo "house-rules: refusing to pass - .local/src/tmux/ did not enumerate" >&2
    rc=1
  elif [ "${#missing[@]}" -gt 0 ]; then
    echo "house-rules: FAILED - tmux script with no source guard (tests cannot source it):" >&2
    printf '  %s\n' "${missing[@]}" >&2
    echo '  Add: [[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0   (before the verb dispatch)' >&2
    rc=1
  else
    echo "house-rules: every tmux script has a source guard"
  fi
}

# RULE 3: no command piped into head, or into grep -q, in a pipefail script. The reader leaves
# early (head after its count, grep -q, --quiet or --silent on its first match), the producer's
# next write hits a closed pipe, and under pipefail its death is the pipeline's status: jq prints
# "writing output failed: Broken pipe", and where a launcher leaves SIGPIPE ignored (systemd does;
# agentctl runners did until ar-10085) grep and sed print "write error: Broken pipe" per write, and
# a match reads as none (ar-1795: 311 lines from one release-state grep; ar-9637, ar-8536).
# Any producer can do it, a builtin (printf, compgen), git, rbw or a shell function alike, so the
# match names none (ar-2499). For grep -q use a here-string, never a pipe: `grep -q RE <<<"$v"`
# for a variable, `grep -q RE <<<"$(cmd)"` for a command. For head cap inside the producer when it
# can: jq `first(...)` or `limit(n; ...)`, `grep -m N`, `sed -n '/re/{s///p;q;}'`, `find ... -print
# -quit`. A producer fed by another process must read to EOF (jq `[inputs | ...] | .[:$max][]`), and
# one that cannot cap pipes into a consumer that does, `awk 'NR<=N'`, so nothing upstream meets a
# closed pipe. A script with no pipefail is not flagged; a library is, as it runs under its caller's:
# a file under a lib/ directory, or a .sh or .bash with no #! first line (lib/plan-phases.sh,
# tests/helpers/*.bash), which nothing runs and a caller sources. Every .bats file is flagged too:
# a test that sources a pipefail script runs under its pipefail, and which one does is not in its text.
# fleet_dispatch_capability.bats read "no (external)" from an intact policy.md once the section it
# greps outgrew sed's 4 KB write (nightly run 51275619380, ar-11554).
# The match, quote-aware and across continued lines, is tests/lint-head.awk.
rule_pipe_readers() {
  pipe_files=()
  for f in "${FILES[@]}"; do
    case "$f" in
      */lib/*) ;;
      *)
        first=
        IFS= read -r first <"$f" 2>/dev/null || true
        case "$first" in
          '#!'*) grep -qE '^\s*set -[a-zA-Z]*o pipefail|^\s*set -[a-zA-Z]*[[:space:]]+-o pipefail' "$f" 2>/dev/null || continue ;;
        esac
        ;;
    esac
    pipe_files+=("$f")
  done
  mapfile -t -d '' -O "${#pipe_files[@]}" pipe_files < <(scope_bats)
  # One awk takes 5 s over the bats files (2026-12-23), so four share them. The scan's own status, which
  # pipefail carries past the sort, is read first, as in RULE 4.
  pipe_hits=$(printf '%s\0' "${pipe_files[@]}" | xargs -0 -r -P 4 -n 50 awk -f tests/lint-head.awk | sort -t: -k1,1 -k2,2n)
  pipe_rc=$?
  if [ "$pipe_rc" -ne 0 ]; then
    echo "house-rules: FAILED - the scan for pipes into head or grep -q did not run cleanly (status $pipe_rc)" >&2
    rc=1
  elif [ -n "$pipe_hits" ]; then
    echo "house-rules: FAILED - command piped into head or grep -q in a pipefail script or a bats file (it dies of SIGPIPE):" >&2
    printf '%s\n' "$pipe_hits" | sed 's/^/  /' >&2
    echo "  grep -q: a here-string, grep -q RE <<<\"\$v\" or <<<\"\$(cmd)\". head: cap inside the producer (jq first(...), grep -m N, sed '/re/{s///p;q;}', find -print -quit) or read to EOF (| awk 'NR<=N'). See tests/lint.sh." >&2
    rc=1
  else
    echo "house-rules: no command piped into head or grep -q under pipefail"
  fi
}

# RULE 4: no bare `sleep N` in a bats @test body. A fixed delay is sleep-and-hope: it flakes when
# the machine is slow and wastes the wait when it is fast. Wait on the real event (wait_until
# polls a condition on one bounded cadence) or set the clock the subject reads (`touch -d`, a
# backdated state file). Stub scripts (heredocs), quoted text, a backgrounded `sleep N &` fixture
# and a sleep inside a do...done poll are not flagged; the match is tests/lint-bare-sleep.awk.
# The planted test below is the negative control: if the matcher stops firing, the gate says so
# instead of reporting a clean tree it never read.
rule_bare_sleep() {
  planted=$'@test "planted" {\n  sleep 1\n}'
  # The scan's own status is read before its output: a matcher that failed to run prints nothing,
  # and nothing must not read as a clean tree. tests/vendor is pinned bats-core and its libraries,
  # third-party code this repo does not edit.
  sleep_hits=$(scope_bats | xargs -0 -r awk -f tests/lint-bare-sleep.awk)
  sleep_rc=$?
  if ! grep -q . <<<"$(awk -f tests/lint-bare-sleep.awk <<<"$planted")"; then
    echo "house-rules: FAILED - the bare-sleep matcher missed its planted sleep (tests/lint-bare-sleep.awk is broken)" >&2
    rc=1
  elif [ "$sleep_rc" -ne 0 ]; then
    echo "house-rules: FAILED - the bare-sleep scan did not run cleanly (status $sleep_rc)" >&2
    rc=1
  elif [ -n "$sleep_hits" ]; then
    echo "house-rules: FAILED - bare sleep in a bats test body (wait on the event, or touch -d the clock):" >&2
    printf '%s\n' "$sleep_hits" | sed 's/^/  /' >&2
    echo "  Use wait_until, or backdate the file or state the subject reads. See tests/lint.sh." >&2
    rc=1
  else
    echo "house-rules: no bare sleep in a bats test body"
  fi
}

# RULE 5: a hard-coded policy default (a shell ${NAME:-<number>} or ${NAME:=<number>}, a Rust int or float const) under
# .local/{bin,lib,src} is a settings row of its tool or carries a `mechanism: <reason>` comment, and a file holds no
# more uncovered ones than it did at the base; on the start path a time limit is measured (measured:
# p99, tests/start-path-limits.baseline the ones before that rule), and a new limit (MAX, CAP, LIMIT, QUOTA, RESERVE,
# SLOTS) or dispatch gate is load, cost, order or a fact, and a setting the Rust reads (or a shell limit, time or count
# switch) is one something sets or a doc names (else a constant); tests/lint-policy-defaults.py holds the rule. The
# base it counts against is lint_base's; with none (a merge queue run's shallow checkout) the count is skipped and says so, the start-path rule
# still runs: each queue entry's PR run held its own delta to its base tip at zero or less. The planted default is the negative control;
# `sets` sets the plants' switches; `marked` without it is the unset plant, which fails only for being set by nothing;
# `read.rs` is a Rust read of a setting no word marks as a switch, unset on its own.
rule_policy_defaults() {
  pd_args=(--no-base)
  [ -z "$pd_base" ] || pd_args=(--base "$pd_base")
  pd_plant=$(mktemp -d "$T/plant.XXXXXX")
  printf 'n="${NEW_TRIES:-10}"\n' >"$pd_plant/planted"
  printf 'n="${NEW_CAP:-10}" # mechanism: a safety cap\n' >"$pd_plant/capped"
  printf 'n="${NEW_TRIES:-10}" # mechanism: retry count\n' >"$pd_plant/marked"
  printf 'export NEW_TRIES NEW_CAP NEW_COLOR_DIR\n' >"$pd_plant/sets"
  printf 'fn dir() -> Option<String> {\n    crate::env_set("NEW_COLOR_DIR")\n}\n' >"$pd_plant/read.rs"
  # The start-path plant is #5454's line: a guessed deadline under a mechanism: marker.
  mkdir -p "$pd_plant/.local/src/fleet-dispatch"
  printf 'SSH_DEADLINE=$((WORKER_PULL_SECS + 30))   # mechanism: derived\n' >"$pd_plant/.local/src/fleet-dispatch/start"
  if tests/lint-policy-defaults.py "$pd_plant/planted" "$pd_plant/sets" >/dev/null 2>&1 \
    || tests/lint-policy-defaults.py "$pd_plant/capped" "$pd_plant/sets" >/dev/null 2>&1 \
    || ! tests/lint-policy-defaults.py "$pd_plant/marked" "$pd_plant/sets" >/dev/null 2>&1 \
    || tests/lint-policy-defaults.py "$pd_plant/marked" >/dev/null 2>&1 \
    || tests/lint-policy-defaults.py "$pd_plant/read.rs" >/dev/null 2>&1 \
    || ! tests/lint-policy-defaults.py "$pd_plant/read.rs" "$pd_plant/sets" >/dev/null 2>&1 \
    || tests/lint-policy-defaults.py --start-baseline /dev/null "$pd_plant/.local/src/fleet-dispatch/start" >/dev/null 2>&1; then
    echo "house-rules: FAILED - the policy-default lint missed a planted default, unclassed limit, setting nothing sets or guessed start limit, or refused its marked one (tests/lint-policy-defaults.py is broken)" >&2
    rc=1
  elif ! tests/lint-policy-defaults.py "${pd_args[@]}"; then
    rc=1
  fi
}

# RULE 7: a variable handed to jq as --argjson says why it is small. One argv entry caps at 128 KB,
# so a value that grows with a store, log, board or record ends in "Argument list too long" (inbox-triage
# twice: #4803, #4855). Data-sized JSON goes on stdin or `--slurpfile name <(printf '%s\n' "$v")`;
# --argjson keeps a value that cannot grow, marked `# bounded: <why>`. Only a line this change adds is
# checked, against rule 5's base, so the sites already on main (`tests/lint-argjson.py --all` lists
# them) block nothing until they are worked down. The planted site is the negative control.
rule_argjson() {
  aj_plant=$(mktemp -d "$T/plant.XXXXXX")
  printf 'jq -n --argjson seen "$seen" %s\n' "'\$seen'" >"$aj_plant/planted" # bounded: planted text for the control, never run
  printf 'jq -n --argjson seen "$seen" %s # bounded: one pass, capped\n' "'\$seen'" >"$aj_plant/marked" # bounded: planted text for the control, never run
  if tests/lint-argjson.py --all "$aj_plant/planted" >/dev/null 2>&1 \
    || ! tests/lint-argjson.py --all "$aj_plant/marked" >/dev/null 2>&1; then
    echo "house-rules: FAILED - the argjson lint missed its planted site or refused its marked one (tests/lint-argjson.py is broken)" >&2
    rc=1
  elif [ -z "$pd_base" ]; then
    unchecked "no base to read the added lines against"
  elif ! tests/lint-argjson.py --base "$pd_base" "${FILES[@]}"; then
    rc=1
  fi
}

# RULE 9: a test sources an entry script (.local/bin/<x>, or a tool's own .local/src/<tool>/<tool>) through
# source_untraced (tests/helpers/sandbox.bash), never bare. An entry script loads its libs and settings at source
# time, and under bats' DEBUG trap that cost about 1 s in every test's setup (fleet-dispatch: 1.2 s against 0.2 s
# untraced, ar-9947). The planted lines are the controls: three bare sources it must catch (a .local/bin script, two
# tools' own entries), one library it must pass. A split tool's bash entry is
# .local/src/<tool>/<tool>, which its .local/bin link reaches.
rule_untraced_source() {
  su_re='^[^#]*(^|[;&|({[:space:]])(source|\.)[[:space:]]+"?\$\{?REPO_ROOT\}?/\.local/(bin/|src/([^/"]+)/\4("|$|[[:space:]]))'
  if ! grep -qE "$su_re" <<<'  . "$REPO_ROOT/.local/bin/skill-drift"'; then
    echo "house-rules: FAILED - the bare-source match missed its planted .local/bin line (tests/lint.sh rule 9 is broken)" >&2
    rc=1
  elif ! grep -qE "$su_re" <<<'  . "$REPO_ROOT/.local/src/claude-recall/claude-recall"'; then
    echo "house-rules: FAILED - the bare-source match missed its planted claude-recall entry line (tests/lint.sh rule 9 is broken)" >&2
    rc=1
  elif ! grep -qE "$su_re" <<<'  (source "$REPO_ROOT/.local/src/schedules-sync/schedules-sync" && x)'; then
    echo "house-rules: FAILED - the bare-source match missed its planted .local/src line (tests/lint.sh rule 9 is broken)" >&2
    rc=1
  elif grep -qE "$su_re" <<<'  source "$REPO_ROOT/.local/src/tmux/servers.sh"'; then
    echo "house-rules: FAILED - the bare-source match took a library for an entry script (tests/lint.sh rule 9 is broken)" >&2
    rc=1
  elif su_hits=$(git grep -nE "$su_re" -- tests ':!tests/vendor' ':!tests/lint.sh'); then
    echo "house-rules: FAILED - a test sources an entry script bare, so bats traces every command it runs:" >&2
    printf '%s\n' "$su_hits" | sed 's/^/  /' >&2
    echo "  Use source_untraced \"\$REPO_ROOT/.local/bin/<script>\", or \"\$REPO_ROOT/.local/src/<tool>/<tool>\" for a tool whose .local/bin link is a Rust front, such as fleet-dispatch (tests/helpers/sandbox.bash)." >&2
    rc=1
  else
    echo "house-rules: every test sources an entry script through source_untraced"
  fi
}

# RULE 10: a temp file has an owner that removes it however the run ends: a trap that names it, a move into place, an
# exec that opens it before an rm unlinks it,
# or a dir the script owns; in a fleet tool, its SCRATCH (scratch_mktemp, .local/lib/scratch.sh, which fails with no
# SCRATCH rather than make a bare temp, so the lint can pass it without tracing scratch_open). A trailing rm is
# no owner: a timeout, a systemd stop or oomd's TERM skips it, and on a tmpfs /tmp each leaked file is RAM the user
# slice never gets back (razer: 11 GiB of /tmp, 21 OOM kills, ar-10135). Rule 8's caller cleanup is that same
# trailing rm, so it frees a temp on a normal return only. Checked: every shell file under .local/src/fleet-* and
# .local/src/agent-queue, and any under .local/bin or .local/src this change touches (against rule 5's base);
# `tests/lint-mktemp.py <file>...` lists the rest of the tree. The planted sites are the controls.
rule_mktemp_owner() {
  mk_plant=$(mktemp -d "$T/plant.XXXXXX")
  printf '%s\n' 'f=$(mktemp)' 'rm -f "$f"' >"$mk_plant/planted"
  printf '%s\n' 'f=$(mktemp)' "trap 'rm -f \"\$f\"' EXIT" 'd=$(mktemp -d "$SCRATCH/x.XXXXXX")' 's=$(scratch_mktemp)' \
    't=$(mktemp "$out.XXXXXX")' 'mv -f "$t" "$out"' 'a=$(mktemp)' 'exec {w}>"$a" {r}<"$a"' 'rm -f -- "$a"' >"$mk_plant/owned"
  declare -A mk_touched=()
  if [ -n "$pd_base" ]; then
    while IFS= read -r f; do mk_touched[$f]=1; done < <(git -c core.quotePath=false diff --name-only "$pd_base")
  fi
  mk_files=()
  for f in "${FILES[@]}"; do
    case "$f" in
      .local/src/fleet-*/* | .local/src/agent-queue/*) mk_files+=("$f") ;;
      .local/bin/* | .local/src/*) [ -z "${mk_touched[$f]:-}" ] || mk_files+=("$f") ;;
    esac
  done
  if tests/lint-mktemp.py "$mk_plant/planted" >/dev/null 2>&1 || ! tests/lint-mktemp.py "$mk_plant/owned" >/dev/null 2>&1; then
    echo "house-rules: FAILED - the mktemp lint missed its planted bare temp or refused an owned one (tests/lint-mktemp.py is broken)" >&2
    rc=1
  elif [ "${#mk_files[@]}" -eq 0 ]; then
    echo "mktemp-owner: no fleet or changed script to check"
  elif ! mk_hits=$(tests/lint-mktemp.py "${mk_files[@]}"); then
    echo "house-rules: FAILED - a temp file only a trailing rm removes, which a kill skips:" >&2
    printf '%s\n' "$mk_hits" | sed 's/^/  /' >&2
    echo "  Give it an owner: scratch_mktemp (.local/lib/scratch.sh) in a fleet tool, else a trap that names it or a mv into place (tests/lint.sh rule 10)." >&2
    rc=1
  else
    echo "house-rules: every temp in ${#mk_files[@]} fleet or changed script(s) has an owner"
  fi
}

# RULE 12: stderr goes to /dev/null before an input file opens, never after. Bash applies redirects left to right, so in
# `read -r x <"$f" 2>/dev/null` the open of a missing $f fails and logs while stderr still points at the log; write
# `read -r x 2>/dev/null <"$f"` (fleet-dispatch logged "canary-idle: No such file" each pass, #6119, ar-10234). A
# </dev/null source always opens, so it passes. The planted lines are the controls: one it must catch, four it must pass.
rule_redirect_order() {
  rd_re='^[[:space:]]*[^#[:space:]].*[^<]<[[:space:]]*("|\$|~|/([^d]|d[^e]|de[^v]|dev[^/]|dev/[^n]))[^|;&'"'"')]*[[:space:]][2&]>[[:space:]]*/dev/null'
  if ! grep -qE "$rd_re" <<<'  read -r a b < "$f" 2>/dev/null || :'; then
    echo "house-rules: FAILED - the redirect-order match missed its planted line (tests/lint.sh rule 12 is broken)" >&2
    rc=1
  elif grep -E "$rd_re" <<<$'  read -r a 2>/dev/null <"$f"\n  x </dev/null 2>/dev/null\n  cat <<<"$x" 2>/dev/null\n  jq \'. < $n\' "$f" 2>/dev/null'; then
    echo "house-rules: FAILED - the redirect-order match took a planted good line (tests/lint.sh rule 12 is broken)" >&2
    rc=1
  elif [ "$SCOPED" = 1 ] && [ "${#CHANGED[@]}" -eq 0 ]; then
    echo "house-rules: redirect-order: --changed names no file"
  elif rd_hits=$(git grep -nE "$rd_re" -- "${CHANGED[@]:-.}" ':!tests/vendor' ':!*.md' ':!tests/lint.sh'); then
    echo "house-rules: FAILED - stderr is silenced after an input file opens, so a missing file still logs:" >&2
    printf '%s\n' "$rd_hits" | sed 's/^/  /' >&2
    echo "  Put 2>/dev/null before the file: read -r x 2>/dev/null <\"\$f\". See tests/lint.sh rule 12." >&2
    rc=1
  else
    echo "house-rules: every input file opens after stderr is silenced"
  fi
}

# RULE 13: a bats fixture loop of 1000 passes or more starts no process per pass: no $(...) in a one-line
# `for i in $(seq N); do ...; done` body. Each pass forks, so the fixture's time grows with the runner's load,
# not its work: inbox_plan.bats's 3000-row board ran 10 s on a quiet runner and 239 s on a loaded one, which
# cut its job at the 10m guard (ar-10327). Compute the value once before the loop, or write the rows with
# one awk. $((...)) arithmetic forks nothing and passes. The planted lines are the controls.
rule_fork_loop() {
  fl_re='for [A-Za-z_][A-Za-z_0-9]* in (\$\(seq( +[0-9]+)* +[0-9]{4,} *\)|\{[0-9]+\.\.[0-9]{4,}\}) *; *do .*\$\([^(]'
  if ! grep -qE "$fl_re" <<<'  rows="$(for i in $(seq 1 3000); do printf "%s %s\n" "$i" "$(printf x)"; done)"'; then
    echo "house-rules: FAILED - the fork-loop match missed its planted line (tests/lint.sh rule 13 is broken)" >&2
    rc=1
  elif grep -E "$fl_re" <<<$'  for i in $(seq 3000); do printf "%s\\n" "$((i + 1))"; done\n  for i in $(seq 200); do x="$(date)"; done\n  for i in {1..999}; do y=$(date); done'; then
    echo "house-rules: FAILED - the fork-loop match took a planted good line (tests/lint.sh rule 13 is broken)" >&2
    rc=1
  elif fl_hits=$(git grep -nE "$fl_re" -- 'tests/*.bats' ':!tests/vendor'); then
    echo "house-rules: FAILED - a bats fixture loop starts a process on each of its 1000+ passes, so it slows with runner load:" >&2
    printf '%s\n' "$fl_hits" | sed 's/^/  /' >&2
    echo "  Compute the value once before the loop, or write the rows with one awk. See tests/lint.sh rule 13." >&2
    rc=1
  else
    echo "house-rules: no bats fixture loop forks on each of 1000+ passes"
  fi
}

# RULE 15: dead code no compiler reports, this repo's knip (ar-10441). rustc fails a crate on what it sees (dead_code,
# the unused_crate_dependencies each crate root turns on and the dead_code_pub_in_binary of the workspace lints, through
# tests/rust.sh's clippy -D warnings); tests/lint-dead-code.py finds the rest: a .local/lib shell function, a library
# pub fn, a top-level Python def with no caller outside tests, a .local/bin tool or .local/src dir nothing names, and an
# agent-core verb or fleet-bench store op no tracked file calls (ar-12369).
# tests/dead-code.baseline names the ones that stay, each with why, and only shrinks. The planted repo is the control:
# each kind's dead item must fail and its live one pass, a bin and a dir an inventory names (tests/doc_inventory.py) still dead.
rule_dead_code() {
  df_plant=$(mktemp -d "$T/plant.XXXXXX")
  mkdir -p "$df_plant/.local/lib" "$df_plant/.local/bin" "$df_plant/.local/src/k/src" "$df_plant/.local/src/gone" "$df_plant/tests"
  printf '%s\n' 'dead_one() { :; }' 'live_one() { :; }' >"$df_plant/.local/lib/x.sh"
  printf '%s\n' 'def dead_py():' '    pass' 'def live_py():' '    pass' >"$df_plant/.local/lib/m.py"
  printf '%s\n' 'pub fn dead_rs() {}' 'pub fn live_rs() {}' '#[cfg(test)]' 'mod tests { fn t() { super::dead_rs(); } }' >"$df_plant/.local/src/k/src/lib.rs"
  printf '%s\n' 'fn main() { k::live_rs(); }' >"$df_plant/.local/src/k/src/main.rs"
  mkdir -p "$df_plant/.local/src/fleet/src/core_cli"
  printf '%s\n' 'match g {' '    "grp" => grp::run(rest),' '}' >"$df_plant/.local/src/fleet/src/core_cli/mod.rs"
  printf '%s\n' 'fn run(rest: &[&str]) {' '    match rest {' '        ["dead-verb"] => 0,' '        ["live-verb"] => 0,' '    }' '}' >"$df_plant/.local/src/fleet/src/core_cli/grp.rs"
  printf '%s\n' x >"$df_plant/.local/src/gone/x"
  printf '%s\n' '# dead_one is named in a comment only' 'live_one' 'live_py' 'cargo run --manifest-path .local/src/k/Cargo.toml' 'cargo run --manifest-path .local/src/fleet/Cargo.toml grp live-verb' >"$df_plant/.local/bin/y"
  printf '%s\n' x >"$df_plant/.local/bin/dead-tool"
  printf '%s\n' 'Run y.' '<!-- inventory -->' '| `dead-tool` | `gone` |' >"$df_plant/README.md"
  printf '%s\n' 'dead_one dead_py dead-tool gone' >"$df_plant/tests/t.bats"
  : >"$df_plant/none.baseline"
  git -C "$df_plant" init -q && git -C "$df_plant" add -A
  df_out=$(tests/lint-dead-code.py --root "$df_plant" --baseline "$df_plant/none.baseline" 2>&1 | cut -d: -f1 | tr '\n' ,)
  if [ "$df_out" != "sh-fn dead_one,rs-pub dead_rs,py-fn dead_py,bin dead-tool,src-dir gone,verb agent-core," ]; then
    echo "house-rules: FAILED - the dead-code lint missed a planted dead item or took a live one (tests/lint-dead-code.py is broken):" >&2
    printf '  %s\n' "$df_out" >&2
    rc=1
  elif ! df_hits=$(tests/lint-dead-code.py); then
    echo "house-rules: FAILED - dead code, or a stale tests/dead-code.baseline line:" >&2
    printf '%s\n' "$df_hits" | sed 's/^/  /' >&2
    echo "  Delete it (and its test-only cases), or the baseline line. See tests/lint.sh rule 15." >&2
    rc=1
  else
    echo "house-rules: no dead code outside the baseline (sh-fn, rs-pub, py-fn, bin, src-dir, verb)"
  fi
}

# RULE 16: the Rust port adds no bridge and no store-op call, a non-fix change grows no ported tool's bash, and a tool's port ratio (Rust added per bash deleted, .config/port-ratchet/ratio.conf read at the base) does not rise over its bar.
# tests/lint-port-ratchet.py holds the counts and rules: each count is held to its count at rule 5's base, so no
# PR edits a shared baseline, but a tool's own store-op calls may rise in a PR that cuts at least as many lines of its bash (the re-cut port, P144 on). Its --self-test is the negative control. The lines rule reads the PR
# title (LINT_PR_TITLE, which CI sets); with no title it is skipped and says so, and with no base (rule 5) the counts are too.
rule_port_ratchet() {
  if ! tests/lint-port-ratchet.py --self-test; then
    echo "house-rules: FAILED - the port ratchet's controls (tests/lint-port-ratchet.py is broken)" >&2
    rc=1
  elif [ -z "$pd_base" ]; then
    unchecked "no base to count against (its controls ran)"
  elif ! tests/lint-port-ratchet.py --base "$pd_base" ${LINT_PR_TITLE:+--title "$LINT_PR_TITLE"}; then
    rc=1
  fi
}

# RULE 17: docs teach kblab. tests/lint-old-names.py counts each in-scope doc's old command uses (the routes in
# tests/fixtures/kblab-routes.tsv, which kblab's own test writes from its tree) and fails a file whose count rose since
# rule 5's base, naming each new use and its kblab form. It counts the kblab forms the grammar refuses the same way
# (tests/fixtures/kblab-verbs.tsv). Its --self-test is the negative control (.local/src/docs/cli.md rule 14).
rule_old_names() {
  if ! tests/lint-old-names.py --self-test; then
    echo "house-rules: FAILED - the old-name ratchet's controls (tests/lint-old-names.py is broken)" >&2
    rc=1
  elif [ -z "$pd_base" ]; then
    unchecked "no base to count against (its controls ran)"
  elif ! tests/lint-old-names.py --base "$pd_base"; then
    rc=1
  fi
}

# RULE 18: a fleet tool's Rust module imports no tool in a higher layer of .config/shape-grow/coupling.conf, runs no
# tool built from the crate, itself included, as a program and sources no bash lib, and no file of fleet or fleet-base runs sleep, date, uname,
# hostname or a fixed jq filter, which std and the fleet and fleet-base modules do, and no top modules of fleet import
# each other in a circle. The first three hold past the `upward`,
# `spawn`, `self` and `sourced` debt lines there; the max on such a line is read at rule 5's base too, so a PR cannot raise
# its own. Once each tool is its own
# crate an upward import is a cycle Cargo cannot build, and a spawn or sourced lib is that coupling by another road
# (epic ar-10964). tests/lint-layers.py holds the rule; its --self-test is the negative control.
rule_layers() {
  if ! tests/lint-layers.py --self-test; then
    echo "house-rules: FAILED - the layer lint's controls (tests/lint-layers.py is broken)" >&2
    rc=1
  elif ! ly_hits=$(tests/lint-layers.py ${pd_base:+--base "$pd_base"}); then
    echo "house-rules: FAILED - a fleet tool's Rust imports up a layer, runs a crate tool or a program std replaces, sources a bash lib, or its modules import each other in a circle:" >&2
    printf '%s\n' "$ly_hits" | sed 's/^/  /' >&2
    echo "  Import down a layer or move the shared piece down; call the tool's code, not its binary; port the lib's function or run it as a program; call the function a program's line names; move what closes a circle down to a module both import. See tests/lint.sh rule 18." >&2
    rc=1
  else
    echo "house-rules: no fleet tool's Rust imports up a layer, spawns a crate tool, itself or a program std replaces, or sources a bash lib, and its modules import in no circle"
  fi
}

# RULE 19: an extern "C" declaration of a Linux-only symbol (memfd_create, inotify, pidfd, epoll...) carries a Linux
# cfg. macOS has no such symbol, so one ungated line fails the whole crate's link there: the mac-mini built no fleet
# tool from 2026-12-28, and its git-credential-forgejo answered nothing (hc-2515). CI's macOS
# check (tests/rust.sh MAC_CHECK) only type-checks, so this holds the link; tests/lint-linux-ffi.awk is the match. The planted files are the controls.
rule_linux_ffi() {
  lf_plant=$(mktemp -d "$T/plant.XXXXXX")
  printf '%s\n' 'extern "C" {' '    fn dup2(from: i32, to: i32) -> i32;' '    fn memfd_create(name: *const c_char, flags: u32) -> i32;' '}' >"$lf_plant/bad.rs"
  printf '%s\n' '#[cfg(target_os = "linux")]' 'extern "C" {' '    fn inotify_init1(flags: i32) -> i32;' '}' \
    '#[cfg(not(target_os = "linux"))]' 'extern "C" {' '    fn dup2(from: i32, to: i32) -> i32;' '}' >"$lf_plant/good.rs"
  printf '%s\n' '//! doc' '#![cfg(target_os = "linux")]' 'extern "C" {' '    fn pidfd_open(pid: i32, flags: u32) -> i32;' '}' >"$lf_plant/module.rs"
  printf '%s\n' '#[cfg(not(target_os = "linux"))]' 'extern "C" {' '    fn epoll_create1(flags: i32) -> i32;' '}' >"$lf_plant/negated.rs"
  if [ "$(awk -f tests/lint-linux-ffi.awk "$lf_plant/bad.rs" "$lf_plant/negated.rs" | wc -l)" -ne 2 ]; then
    echo "house-rules: FAILED - the Linux-FFI match missed a planted ungated declaration (tests/lint-linux-ffi.awk is broken)" >&2
    rc=1
  elif [ -n "$(awk -f tests/lint-linux-ffi.awk "$lf_plant/good.rs" "$lf_plant/module.rs")" ]; then
    echo "house-rules: FAILED - the Linux-FFI match took a planted gated declaration (tests/lint-linux-ffi.awk is broken)" >&2
    rc=1
  elif lf_hits=$(git grep -lz 'extern "C"' -- '*.rs' ':!tests/vendor' | xargs -0 -r awk -f tests/lint-linux-ffi.awk) && [ -n "$lf_hits" ]; then
    echo "house-rules: FAILED - a Linux-only symbol is declared with no Linux cfg, so the crate cannot link on macOS:" >&2
    printf '%s\n' "$lf_hits" | sed 's/^/  /' >&2
    echo '  Put #[cfg(target_os = "linux")] on its extern "C" block (or #![cfg(target_os = "linux")] on its module) and give macOS its own path. See tests/lint.sh rule 21.' >&2
    rc=1
  else
    echo "house-rules: every Linux-only extern symbol is behind a Linux cfg"
  fi
}

# ── shellcheck ───────────────────────────────────────────────────────────────
# One batch, named by the index of its first file. With LINT_DEADLINE (epoch seconds; tests.yml's lint job sets it under
# its timeout) a batch gets only the time left, and one that meets the deadline leaves a .stopped file: a stall then
# ends as a named red with its evidence, where the job timeout cancelled it with neither (run 50238186535, ar-10331).
shellcheck_batch() {
  local left cmd=("$SHELLCHECK" --severity="$SEVERITY" -x "${FILES[@]:$1:SHELLCHECK_BATCH}")
  if [ -n "${LINT_DEADLINE:-}" ]; then
    left=$((LINT_DEADLINE - $(date +%s)))
    if [ "$left" -le 0 ]; then : >"$T/$name.stopped"; rc=1; return; fi
    cmd=(timeout -k 10 "$left" "${cmd[@]}")
  fi
  "${cmd[@]}" && return
  # 124 is timeout's stop, 137 its kill 10 s later; either before the deadline is the batch's own exit.
  case $? in 124 | 137) [ -z "${LINT_DEADLINE:-}" ] || [ "$(date +%s)" -lt "$LINT_DEADLINE" ] || : >"$T/$name.stopped" ;; esac
  rc=1
}

# The verdict: one line for all batches, once they have ended. At the deadline it says how far the pass got and
# what CPU this container had: cpu.weight 1 is a request that never applied (a normal pod's is 37), and cpu.stat's
# usage_usec against the wall says whether the pass was starved or busy. The pass needs about 200 CPU-s.
shellcheck_verdict() {
  local i n=0 first='' weight stat bad=0
  for ((i = 0; i < ${#FILES[@]}; i += SHELLCHECK_BATCH)); do
    [ "$(cat "$T/shellcheck-$i.rc" 2>/dev/null)" = 0 ] || bad=1
    # No .rc: the batch never started (job, past the deadline) or was killed, so its files are not checked either.
    if [ -e "$T/shellcheck-$i.stopped" ] || [ ! -e "$T/shellcheck-$i.rc" ]; then first=${first:-${FILES[$i]}}; else n=$((n + SHELLCHECK_BATCH)); fi
  done
  if [ -n "$first" ]; then
    [ "$n" -le "${#FILES[@]}" ] || n=${#FILES[@]}
    weight=$(cat /sys/fs/cgroup/cpu.weight 2>/dev/null) || weight=unreadable
    stat=$(tr '\n' ' ' 2>/dev/null </sys/fs/cgroup/cpu.stat) || stat=unreadable
    echo "shellcheck: STOPPED at the lint deadline, $n of ${#FILES[@]} files checked; the first batch it stopped at starts with $first" >&2
    echo "shellcheck: this container's cgroup: cpu.weight $weight; cpu.stat $stat" >&2
  fi
  # The count is on both lines: it is the one number that shows an under-selected input list.
  if [ "$bad" -eq 0 ]; then
    echo "shellcheck: clean at severity=$SEVERITY (${#FILES[@]} files)"
  else
    echo "shellcheck: FAILED at severity=$SEVERITY (${#FILES[@]} files)" >&2
  fi
  ran+=("shellcheck")
}

# RULE 19: a test copies no built Rust front (a .local/bin link into ../src/target/release, or that dir's file) out of the
# repo with cp. A shard's /tmp is 1 GB of memory and bats keeps every test's dir until the run ends, so a copy a test
# is the binary times the file's tests: docs_cleanup_dups.bats left 441 MB and agent_land_moved_code.bats 173 MB in
# unit 13/24 (merge_group run 52858537367, ar-12630). sandbox_share_built (tests/helpers/sandbox.bash) hard links the
# run's one copy. The planted lines are the controls.
rule_built_copy() {
  local fronts bc_re bc_hits
  fronts=$(find .local/bin -maxdepth 1 -lname '../src/target/release/*' -printf '%f\n' | sort | sed 's/[.+]/\\&/g' | paste -sd'|')
  bc_re="(^|[^[:alnum:]_-])cp [^;&|]*(REPO_ROOT[}]?|\.\.)/\.local/(bin/($fronts)|src/target/release/[[:alnum:]_.-]+)([^[:alnum:]_.-]|\$)"
  if [ -z "$fronts" ]; then
    echo "house-rules: refusing to pass - no .local/bin link into ../src/target/release enumerated (tests/lint.sh rule 19)" >&2
    rc=1
  elif ! grep -qE "$bc_re" <<<'  cp "$(realpath "$REPO_ROOT/.local/bin/agent-queue")" "$LAND"' ||
    ! grep -qE "$bc_re" <<<'  cp "$BATS_TEST_DIRNAME/../../.local/src/target/release/x" "$HOME/"'; then
    echo "house-rules: FAILED - the built-copy match missed its planted line (tests/lint.sh rule 19 is broken)" >&2
    rc=1
  elif grep -E "$bc_re" <<<$'  cp "$BATS_TEST_TMPDIR/.local/bin/agent-queue" "$x"\n  cp "$REPO_ROOT/.local/bin/agent-queue-x" "$x"\n  sandbox_share_built "$REPO_ROOT/.local/bin/agent-queue" "$x"'; then
    echo "house-rules: FAILED - the built-copy match took a planted good line (tests/lint.sh rule 19 is broken)" >&2
    rc=1
  elif bc_hits=$(git grep -nE "$bc_re" -- 'tests/*.bats' 'tests/*.bash' ':!tests/vendor'); then
    echo "house-rules: FAILED - a test copies a built Rust front into its own dir, which bats keeps in the memory /tmp until the run ends:" >&2
    printf '%s\n' "$bc_hits" | sed 's/^/  /' >&2
    echo "  Use sandbox_share_built <built file> <dest> (tests/helpers/sandbox.bash): one copy a run, hard linked. See tests/lint.sh rule 19." >&2
    rc=1
  else
    echo "house-rules: no test copies a built Rust front into its own dir"
  fi
}

# RULE 22: a tool's Rust builds no git command of its own. agent_core::forge::remote::git_cmd (and git, git_via,
# git_result over it) is the one git client, and agent_core::git_fixture the one a test's throwaway repo uses; about 80
# hand-built `Command::new("git")` calls with their own private helpers grew in fleet, hub-core and notes-cli before
# (P9 and P11 of epic ar-12361). An argv a
# fleet runner runs (`["git", "-C", dir, ...]` under timeout or creds) is the runner's words, not a built command. The
# planted lines are the controls.
rule_raw_git() {
  local rg_re='Command::new\([[:space:]]*"git"' rg_hits rg_rc=0
  if ! grep -qE "$rg_re" <<<'    let mut c = std::process::Command::new("git");' ||
    ! grep -qE "$rg_re" <<<'        Command::new( "git").args(["status"])'; then
    echo "house-rules: FAILED - the raw-git match missed its planted line (tests/lint.sh rule 22 is broken)" >&2
    rc=1
  elif grep -E "$rg_re" <<<$'    let c = git_cmd(dir, &["status"]);\n    Command::new("gitleaks");\n    Command::new(git_bin)'; then
    echo "house-rules: FAILED - the raw-git match took a planted good line (tests/lint.sh rule 22 is broken)" >&2
    rc=1
  fi
  [ "$rc" -eq 0 ] || return
  rg_hits=$(git grep -nE "$rg_re" -- '*.rs' ':!.local/src/agent-core/src/forge/remote.rs' \
    ':!.local/src/agent-core/src/git_fixture.rs') || rg_rc=$?
  # git grep exits 1 for no match; above that the scan itself failed, which is no pass.
  if [ "$rg_rc" -gt 1 ]; then
    echo "house-rules: FAILED - the raw-git scan did not run cleanly (git grep status $rg_rc)" >&2
    rc=1
  elif [ "$rg_rc" -eq 0 ]; then
    echo "house-rules: FAILED - Rust builds its own git command:" >&2
    printf '%s\n' "$rg_hits" | sed 's/^/  /' >&2
    echo "  Build it with agent_core::forge::remote::git_cmd (or call git, git_result or git_via); a test repo uses agent_core::git_fixture. See tests/lint.sh rule 22." >&2
    rc=1
  else
    echo "house-rules: no Rust builds its own git command"
  fi
}

# RULE 23: a doc names no repo file that is gone. tests/lint-doc-paths.py reads the code spans of every tracked
# Markdown file but CHANGELOG.md that start with .local/, .config/, ./ or ../ and fails one whose path is neither
# tracked nor ignored (the private overlay's files and build output stay unread). Its --self-test is the negative
# control: a planted gone path must fail and a live, ignored or pattern span pass (ar-12779).
rule_doc_paths() {
  if ! tests/lint-doc-paths.py --self-test; then
    echo "house-rules: FAILED - the doc-path check's controls (tests/lint-doc-paths.py is broken)" >&2
    rc=1
  elif ! tests/lint-doc-paths.py; then
    rc=1
  fi
}

# RULE 20: Rust test code holds no temp dir guard of its own: an `impl Drop for` in a test whose drop removes a dir or
# file is a copy of agent_core::scratch::Scratch (fleet-base's test_util re-exports it), which every crate's tests use
# (P9 of ar-12361 folded about twenty copies). The match is tests/lint-test-copy.awk's `scratch` rule; a guard that owns more than a
# dir (a git worktree, a signal handler) is production code, which the rule does not read. The planted copy is the
# control, and the planted `#[cfg(test)] mod tests;` line with a production guard after it the good one.
rule_scratch_copy() {
  local sc_hits sc_rc
  sc_hits=$(git ls-files -z -- '*.rs' ':!.local/src/agent-core/src/scratch.rs' | xargs -0 -r awk -v rule=scratch -f tests/lint-test-copy.awk)
  sc_rc=$?
  if ! grep -q . <<<"$(awk -v rule=scratch -f tests/lint-test-copy.awk <<<$'#[cfg(test)]\nmod tests {\n    struct Dir(PathBuf);\n    impl Drop for Dir {\n        fn drop(&mut self) {\n            let _ = std::fs::remove_dir_all(&self.0);\n        }\n    }\n}')"; then
    echo "house-rules: FAILED - the scratch-copy match missed its planted guard (tests/lint.sh rule 20 is broken)" >&2
    rc=1
  elif grep -q . <<<"$(awk -v rule=scratch -f tests/lint-test-copy.awk <<<$'#[cfg(test)]\nmod tests;\n\nimpl Drop for Run {\n    fn drop(&mut self) {\n        let _ = std::fs::remove_dir_all(&self.0);\n    }\n}')"; then
    echo "house-rules: FAILED - the scratch-copy match took a planted production guard (tests/lint.sh rule 20 is broken)" >&2
    rc=1
  elif [ "$sc_rc" -ne 0 ]; then
    echo "house-rules: FAILED - the scratch-copy scan did not run cleanly (status $sc_rc)" >&2
    rc=1
  elif [ -n "$sc_hits" ]; then
    echo "house-rules: FAILED - a Rust test writes its own temp dir guard:" >&2
    printf '%s\n' "$sc_hits" | sed 's/^/  /' >&2
    echo "  Use agent_core::scratch::Scratch (fleet_base::test_util::Scratch in fleet), or wrap one. See tests/lint.sh rule 20." >&2
    rc=1
  else
    echo "house-rules: no Rust test writes its own temp dir guard"
  fi
}

# RULE 21: the fleet's small helpers have one home each (epic ar-10964, P11): no raw epoch read of the system clock, no
# second days_from_civil or stdout_of, no $HOME read that falls back to empty, no status(..) read only for success and
# no second die (a tool's message and its exit code) outside the home module of each.
# tests/lint-helpers.py holds the rule and its homes; its --self-test plants each copy and is the negative control.
rule_helpers() {
  local hp_hits
  if ! tests/lint-helpers.py --self-test; then
    echo "house-rules: FAILED - the helper lint's controls (tests/lint-helpers.py is broken)" >&2
    rc=1
  elif ! hp_hits=$(tests/lint-helpers.py); then
    echo "house-rules: FAILED - a small helper is written again outside its home:" >&2
    printf '%s\n' "$hp_hits" | sed 's/^/  /' >&2
    echo "  Call the home the line names (tests/lint-helpers.py lists them). See tests/lint.sh rule 21." >&2
    rc=1
  else
    echo "house-rules: every small helper (clock read, days_from_civil, stdout_of, empty HOME, queue test item) is read from its home"
  fi
}

# RULE 26: no script asks tmux for one key's bind (`list-keys -T <table> <key>`): tmux 3.7b shows a listing of exactly one
# bind as a status message and leaves stdout empty, so the caller reads "not bound". Only the nightly sweep runs 3.7b, so
# a PR's checks cannot see it (#8046, ar-13409). List the table and pick the key: bind_cmd in tests/helpers/tmux_harness.bash,
# tmux_bind_rows in .local/bin/keys. The planted lines are the controls: two it must catch, five it must pass.
rule_one_key_bind() {
  local ok_re='^[^#]*list-keys[^|;#)]*[[:space:]]-T[[:space:]]+[^][:space:]|;)'"'"']+[[:space:]]+(--[[:space:]]|[^][:space:]|;&<>)}#\\0-9-]|[0-9]([^<>]|$))' ok_hits ok_rc=0
  if [ "$(grep -cE "$ok_re" <<<$'  t list-keys -T prefix "$1" | sed p\n  tmux -S "$s" list-keys -T "$w" -- "$k" 2>/dev/null')" != 2 ]; then
    echo "house-rules: FAILED - the one-key-bind match missed a planted line (tests/lint.sh rule 26 is broken)" >&2
    rc=1
  elif grep -E "$ok_re" <<<$'  t list-keys -T root | bind_cmd "$1"\n  tmux list-keys -N -T "$t" 2>/dev/null |\n  run tmux list-keys -T prefix\n  x="$(tmux list-keys -T root)" y=1\n  list-keys) echo "bind-key -T prefix K x" ;;'; then
    echo "house-rules: FAILED - the one-key-bind match took a planted good line (tests/lint.sh rule 26 is broken)" >&2
    rc=1
  fi
  [ "$rc" -eq 0 ] || return
  ok_hits=$(git grep -nE "$ok_re" -- ':!tests/vendor' ':!*.md' ':!tests/lint.sh') || ok_rc=$?
  if [ "$ok_rc" -gt 1 ]; then
    echo "house-rules: FAILED - the one-key-bind scan did not run cleanly (git grep status $ok_rc)" >&2
    rc=1
  elif [ "$ok_rc" -eq 0 ]; then
    echo "house-rules: FAILED - a script asks tmux for one key's bind, which tmux 3.7b does not print:" >&2
    printf '%s\n' "$ok_hits" | sed 's/^/  /' >&2
    echo "  List the whole table and pick the key (bind_cmd in tests/helpers/tmux_harness.bash). See tests/lint.sh rule 26." >&2
    rc=1
  else
    echo "house-rules: no script asks tmux for one key's bind"
  fi
}

# RULE 27: a y/N at the terminal is asked through fleet_base::tty::yes, which drops the keys typed before the prompt
# shows; a hand-written prompt took a typed-ahead Enter or y as its answer (ar-12945, ar-12948). tty.rs is the helper.
# phone/setup.rs and kblab's main.rs still ask their own way: the cleanup row filed from ar-12948 moves them and drops
# their two exclusions here.
rule_yes_no() {
  local yn_re='\[(y/N|Y/n)\]' yn_hits yn_rc=0
  if ! grep -qE "$yn_re" <<<'    eprint!("{q} [y/N] ");' || grep -qE "$yn_re" <<<'    if !tty::yes("archive it?") {'; then
    echo "house-rules: FAILED - the y/N match misread a planted line (tests/lint.sh rule 27 is broken)" >&2
    rc=1
    return
  fi
  yn_hits=$(git grep -nE "$yn_re" -- '*.rs' ':!.local/src/fleet-base/src/tty.rs' \
    ':!.local/src/fleet/src/phone/setup.rs' ':!.local/src/kblab/src/main.rs') || yn_rc=$?
  # git grep exits 1 for no match; above that the scan itself failed, which is no pass.
  if [ "$yn_rc" -gt 1 ]; then
    echo "house-rules: FAILED - the y/N scan did not run cleanly (git grep status $yn_rc)" >&2
    rc=1
  elif [ "$yn_rc" -eq 0 ]; then
    echo "house-rules: FAILED - Rust asks its own y/N, which a key typed before it shows answers:" >&2
    printf '%s\n' "$yn_hits" | sed 's/^/  /' >&2
    echo "  Ask it with fleet_base::tty::yes(question), which adds the [y/N]. See tests/lint.sh rule 27." >&2
    rc=1
  else
    echo "house-rules: every Rust y/N asks through fleet_base::tty::yes"
  fi
}

# RULE 24: Rust test code writes a fake program through agent_core::exec_stub::write_exec (fleet-base's `fixtures`
# turns it on for fleet), never by setting an exec mode itself: a stub written by hand races another test's fork into
# ETXTBSY (seen on #6257), which write_exec waits out (P36 of ar-12361 folded about twenty copies). It reads every
# crate. The match is tests/lint-test-copy.awk's `exec` rule; the planted stub is the control, and the same mode in
# production code after a `#[cfg(test)] mod tests;` line the good one.
rule_exec_stub() {
  local es_hits es_rc
  es_hits=$(git ls-files -z -- '*.rs' ':!.local/src/agent-core/src/exec_stub.rs' | xargs -0 -r awk -v rule=exec -f tests/lint-test-copy.awk)
  es_rc=$?
  if ! grep -q . <<<"$(awk -v rule=exec -f tests/lint-test-copy.awk <<<$'#[cfg(test)]\nmod tests {\n    fn stub(p: &Path) {\n        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();\n    }\n}')"; then
    echo "house-rules: FAILED - the exec-stub match missed its planted stub (tests/lint.sh rule 24 is broken)" >&2
    rc=1
  elif grep -q . <<<"$(awk -v rule=exec -f tests/lint-test-copy.awk <<<$'#[cfg(test)]\nmod tests;\n\nfn install(p: &Path) {\n    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();\n}')"; then
    echo "house-rules: FAILED - the exec-stub match took a planted production mode (tests/lint.sh rule 24 is broken)" >&2
    rc=1
  elif [ "$es_rc" -ne 0 ]; then
    echo "house-rules: FAILED - the exec-stub scan did not run cleanly (status $es_rc)" >&2
    rc=1
  elif [ -n "$es_hits" ]; then
    echo "house-rules: FAILED - a Rust test writes a fake program by hand:" >&2
    printf '%s\n' "$es_hits" | sed 's/^/  /' >&2
    echo "  Use agent_core::exec_stub::write_exec. See tests/lint.sh rule 24." >&2
    rc=1
  else
    echo "house-rules: every Rust test writes its fake programs with agent_core::exec_stub::write_exec"
  fi
}

# RULE 25: no shipped Rust drops a file write's failure, or writes back what a swallowed read left empty, without a
# `// lossy: <why>` comment (epic ar-12361). tests/lint-lost-io.py holds the match and says what it cannot see; its
# --self-test plants each fault and each good form and is the negative control.
rule_lost_io() {
  local li_hits
  if ! tests/lint-lost-io.py --self-test; then
    echo "house-rules: FAILED - the lost-write lint's controls (tests/lint-lost-io.py is broken)" >&2
    rc=1
  elif ! li_hits=$(tests/lint-lost-io.py); then
    echo "house-rules: FAILED - a file's content can be lost and nothing says so:" >&2
    printf '%s\n' "$li_hits" | sed 's/^/  /' >&2
    echo "  Report the write (agent_core::files::report_write), stop on the failed read, or say why on // lossy:. See tests/lint.sh rule 25." >&2
    rc=1
  else
    echo "house-rules: every file write's failure and every read written back is handled or says why not (// lossy:)"
  fi
}

# ── the run ──────────────────────────────────────────────────────────────────
rules sed-subjects source-guards pipe-readers bare-sleep
py_rules policy-defaults argjson
rules untraced-source
py_rules mktemp-owner
rules redirect-order fork-loop built-copy linux-ffi scratch-copy raw-git one-key-bind exec-stub yes-no
py_rules dead-code port-ratchet old-names layers doc-paths helpers lost-io
# A listed rule with no function ends 127 and reports nothing, and a function no list names never runs.
adrift=$(comm -3 <(compgen -A function rule_ | sed 's/^rule_//; s/_/-/g' | sort) <(printf '%s\n' "${names[@]}" | sort))
[ -z "$adrift" ] || { echo "lint: the rule lists and the rule_ functions differ:" $adrift >&2; rc=1; }
batches=0
if [ "${#FILES[@]}" -eq 0 ]; then
  echo "shellcheck: no shell file to check (--only or --changed named none)"
elif command -v "$SHELLCHECK" >/dev/null 2>&1; then
  batches=1
  for ((i = 0; i < ${#FILES[@]}; i += SHELLCHECK_BATCH)); do job "shellcheck-$i" shellcheck_batch "$i"; done
elif [ "${LINT_REQUIRE_SHELLCHECK:-0}" = 1 ]; then
  # .githooks/pre-push sets this: a push that skipped shellcheck reached CI red on a finding
  # (SC2115, ar-6538). An unmet requirement fails; the install line is the fix.
  echo "shellcheck: NOT INSTALLED, and this run requires it. Install it: pacman -S shellcheck (Arch), apt install shellcheck (Debian), brew install shellcheck (macOS); the installers list it (packages.conf)." >&2
  skipped+=("shellcheck")
  rc=1
else
  echo "shellcheck: NOT INSTALLED (skipped)"
  skipped+=("shellcheck")
fi
wait "${pids[@]}"

for name in "${names[@]}"; do
  cat "$T/$name.out"
  cat "$T/$name.err" >&2
  job_rc=$(cat "$T/$name.rc" 2>/dev/null) || { echo "lint: $name did not finish" >&2; job_rc=1; }
  [ "$job_rc" = 0 ] || rc=1
  case $name in shellcheck-*) continue ;; esac
  if [ -e "$T/$name.skip" ]; then skipped+=("$name"); else ran+=("$name"); fi
done
[ "$batches" -eq 0 ] || shellcheck_verdict

# Say what actually RAN: a skipped gate is not a passing gate, and both exit 0.
printf 'lint: ran %s' "$(IFS=,; echo "${ran[*]:-none}")"
[ "${#skipped[@]}" -gt 0 ] && printf '; SKIPPED (not installed): %s' "$(IFS=,; echo "${skipped[*]}")"
printf '\n'

exit $rc
