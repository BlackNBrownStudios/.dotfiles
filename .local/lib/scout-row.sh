# shellcheck shell=bash
# scout-row.sh: scout_row, how a nightly scout (ladder-scout, lint-scout) files one agent-board row for a key,
# at most once per refile window and at most SCOUT_MAX_ROWS a run. Function definitions only.
#
# The caller sets SCOUT_NAME (its name, in an improvement's --why), SCOUT_NOTES (the notes command),
# SCOUT_FILED (its filed.tsv: key TAB epoch filed), SCOUT_NOW (epoch), SCOUT_REFILE_DAYS, SCOUT_MAX_ROWS and
# SCOUT_DRY (non-empty: say what would be filed, file nothing). scout_row counts into scout_rows (rows tried
# this run), scout_sent (filed or already open), scout_kept (kept as an improvement) and scout_held (held by
# the board's intake), and appends each refusal to scout_bad.
scout_rows=0 scout_sent=0 scout_kept=0 scout_held=0 scout_bad=

# scout_row <key> <title> <detail...>: one board row for the key, once per SCOUT_REFILE_DAYS.
scout_row() {
    local key=$1 title=$2 last rc args=() d err; shift 2
    last=$(awk -F'\t' -v k="$key" '$1 == k {t = $2} END {print t + 0}' "$SCOUT_FILED" 2>/dev/null)
    if (( SCOUT_NOW - last < SCOUT_REFILE_DAYS * 86400 )) && (( last > 0 )); then
        echo "  row for $key: filed $(( (SCOUT_NOW - last) / 86400 )) days ago, kept"
        return 0
    fi
    if (( scout_rows >= SCOUT_MAX_ROWS )); then echo "  $key: held to the next run (at most $SCOUT_MAX_ROWS rows a run)"; return 0; fi
    scout_rows=$((scout_rows + 1))
    if [[ -n "${SCOUT_DRY:-}" ]]; then echo "  would file: $title"; return 0; fi
    for d in "$@"; do args+=(--detail "$d"); done
    err=$("$SCOUT_NOTES" ptask agent-runtime --agent add "${args[@]}" "$title" </dev/null 2>&1 >/dev/null); rc=$?
    # Exit 6 (notes EXIT_GATED) is the board's intake refusing the row, told apart by its notes-cli gate.rs
    # wording as agentctl-docs-cleanup does. The gate takes a runner's row only as an evidenced fault, which a
    # scout's row is not, so the row goes where the gate says, `notes improve` (inbox-triage kept these rows
    # there on 2026-11-28). A full board (the backlog mark), a paused board or the intake hold is no fault: unstamped, the next
    # run files it again. ar-4272: every exit 6 read as a failure, so nightly-measure failed every night after
    # the 11-29 gate.
    if (( rc == 6 )) && grep -qF "takes a session's row only as an evidenced fault" <<<"$err"; then
        # Exit 0 for a line already there too; exit 3 says the text is board work, which the gate just refused: a fault.
        err=$("$SCOUT_NOTES" improve agent-runtime --why "$SCOUT_NAME row; the intake gate takes no scout row" -- "$title" </dev/null 2>&1 >/dev/null); rc=$?
        (( rc == 0 )) && { printf '%s\t%s\n' "$key" "$SCOUT_NOW" >> "$SCOUT_FILED"; scout_kept=$((scout_kept + 1)); echo "  kept as an improvement (the intake gate takes no scout row): $title"; return 0; }
        echo "  could not keep the improvement for $key (notes improve exit $rc${err:+: ${err:0:200}})" >&2; scout_bad="${scout_bad:+$scout_bad, }improvement for $key refused (notes improve exit $rc)"; return 0
    fi
    if (( rc == 6 )) && grep -qE 'intake\.backlog_mark|is paused for intake|intake is closed for every board' <<<"$err"; then
        scout_held=$((scout_held + 1)); echo "  held by the board's intake (backlog mark, pause or hold), filed again next run: $title"; return 0
    fi
    case $rc in
        0|3|4) printf '%s\t%s\n' "$key" "$SCOUT_NOW" >> "$SCOUT_FILED"; scout_sent=$((scout_sent + 1)); echo "  row: $title (exit $rc)" ;;   # 3 a twin is open, 4 the outbox has it
        *) echo "  could not file the row for $key (notes exit $rc${err:+: ${err:0:200}})" >&2; scout_bad="${scout_bad:+$scout_bad, }row for $key refused (notes exit $rc)" ;;
    esac
}

# scout_report VERDICT WORDS: this pass's outcome under agentctl (the nightly-measure step), which reads a
# step that declares none as STALLED; SCOUT_DRY declares nothing. The caller sources agent-proof.sh.
scout_report() { [[ -n "${SCOUT_DRY:-}" ]] || proof_runner_outcome "$@"; }
