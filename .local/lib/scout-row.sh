# shellcheck shell=bash
# scout-row.sh: scout_row, how a nightly scout (ladder-scout, lint-scout) files one agent-board row for a key,
# with the key's cause (scout_cause), at most SCOUT_MAX_ROWS a run, and scout_retire, which closes the rows of
# the keys a complete run no longer found. Function definitions only.
#
# The caller sets SCOUT_NAME (its name: the rows' origin, their causes' prefix and an improvement's --why),
# SCOUT_NOTES (the notes command), SCOUT_FILED (its filed.tsv: key TAB epoch, a key filed, found open, sent to
# the outbox or kept as an improvement), SCOUT_NOW (epoch), SCOUT_REFILE_DAYS, SCOUT_MAX_ROWS and
# SCOUT_DRY (non-empty: say what would be filed, file nothing). scout_row counts into scout_rows (rows filed
# this run, an open one given back), scout_sent (filed or already open), scout_inboxed (sent to the outbox, where inbox-triage files it
# or keeps it as an improvement), scout_kept (kept as an improvement) and scout_held (held by the board's
# intake), and appends each refusal to scout_bad. scout_tally words them for the pass's report.
scout_rows=0 scout_sent=0 scout_inboxed=0 scout_kept=0 scout_held=0 scout_bad=

# shellcheck source=board-keys.sh
. "$(dirname "${BASH_SOURCE[0]}")/board-keys.sh"   # cause_esc, CAUSE_MAX

# scout_cause <key> -> the row's cause: <SCOUT_NAME>:<key>, each byte notes' cause alphabet lacks as =XX
# (cause_esc), so a key's prefix (ladder-scout's harness) stays its cause's; a key too long for that is
# <SCOUT_NAME>:=23<16 hex of its sha1> (an escaped "#", which no escaped key starts with).
scout_cause() {
    local c
    c="$SCOUT_NAME:$(cause_esc "$1" 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._:/@-')"
    (( ${#c} <= CAUSE_MAX )) || c="$SCOUT_NAME:=23$(printf '%s' "$1" | sha1sum | cut -c1-16)"
    printf '%s\n' "$c"
}

# scout_sent_lately <key>: the key was filed, found open, sent to the outbox or kept as an improvement within
# SCOUT_REFILE_DAYS, so it is not sent again before then: a row the human closed is not refiled the next night.
scout_sent_lately() {
    local last
    last=$(awk -F'\t' -v k="$1" '$1 == k {t = $2} END {print t + 0}' "$SCOUT_FILED" 2>/dev/null)
    (( last > 0 && SCOUT_NOW - last < SCOUT_REFILE_DAYS * 86400 ))
}

# scout_row <key> <title> <detail...>: one board row for the key; an open row with its cause is that row
# (notes exit 3), whatever its title says now.
scout_row() {
    local key=$1 title=$2 rc args=() d err; shift 2
    if scout_sent_lately "$key"; then
        echo "  $key: sent within $SCOUT_REFILE_DAYS days, not sent again"
        return 0
    fi
    if (( scout_rows >= SCOUT_MAX_ROWS )); then echo "  $key: held to the next run (at most $SCOUT_MAX_ROWS rows a run)"; return 0; fi
    scout_rows=$((scout_rows + 1))
    if [[ -n "${SCOUT_DRY:-}" ]]; then echo "  would file: $title"; return 0; fi
    for d in "$@"; do args+=(--detail "$d"); done
    err=$("$SCOUT_NOTES" ptask agent-runtime --owner agent add "${args[@]}" "$title" --origin "$SCOUT_NAME" --cause "$(scout_cause "$key")" </dev/null 2>&1 >/dev/null); rc=$?
    # Exit 6 (notes EXIT_GATED) is the board's intake refusing the row, told apart by its notes-cli gate.rs
    # wording as agentctl-docs-cleanup does. The gate takes a runner's row only as an evidenced fault, which a
    # scout's row is not, so the row goes where the gate says, `notes improve` (inbox-triage kept these rows
    # there on 2026-11-28). A paused board (gate.rs's "is paused for intake") is no fault: unstamped, the
    # next run files it again; an exit 6 with neither wording is a failure. ar-4272: every exit 6 read as a failure, so nightly-measure failed every night after
    # the 11-29 gate.
    if (( rc == 6 )) && grep -qF "takes a session's row only as an evidenced fault" <<<"$err"; then
        # Exit 0 for a line already there too; exit 3 says the text is board work, which the gate just refused: a fault.
        err=$("$SCOUT_NOTES" improve agent-runtime --why "$SCOUT_NAME row; the intake gate takes no scout row" -- "$title" </dev/null 2>&1 >/dev/null); rc=$?
        (( rc == 0 )) && { printf '%s\t%s\n' "$key" "$SCOUT_NOW" >> "$SCOUT_FILED"; scout_kept=$((scout_kept + 1)); echo "  kept as an improvement (the intake gate takes no scout row): $title"; return 0; }
        echo "  could not keep the improvement for $key (notes improve exit $rc${err:+: ${err:0:200}})" >&2; scout_bad="${scout_bad:+$scout_bad, }improvement for $key refused (notes improve exit $rc)"; return 0
    fi
    if (( rc == 6 )) && grep -qF 'is paused for intake' <<<"$err"; then
        scout_held=$((scout_held + 1)); echo "  held by the board's intake, filed again next run: $title"; return 0
    fi
    case $rc in
        # 3: its cause's row is open, or the item that owns that cause holds it: no new row, so its slot is given back
        0|3) printf '%s\t%s\n' "$key" "$SCOUT_NOW" >> "$SCOUT_FILED"; scout_sent=$((scout_sent + 1)); (( rc == 0 )) || scout_rows=$((scout_rows - 1))
             echo "  row: $title (exit $rc)" ;;
        # 4: the outbox has it, no row yet. inbox-triage's evidence gate keeps a row with no urgent or high #why/
        # as an improvement, as it kept every lint-scout row from 2026-12-08 (ar-8948), so it is not counted filed.
        4) printf '%s\t%s\n' "$key" "$SCOUT_NOW" >> "$SCOUT_FILED"; scout_inboxed=$((scout_inboxed + 1)); echo "  sent to intake: $title" ;;
        *) echo "  could not file the row for $key (notes exit $rc${err:+: ${err:0:200}})" >&2; scout_bad="${scout_bad:+$scout_bad, }row for $key refused (notes exit $rc)" ;;
    esac
}

# scout_retire <prefix> <key>...: after a complete read, close each open row this scout filed for a key that
# starts with <prefix> (its cause starts with scout_cause's of the prefix) and is not given: its gap is gone.
# A row in hand stays (notes retire); a key past CAUSE_MAX (its sha1 cause) retires only under prefix "".
scout_retire() {
    local prefix=$1 keep=() k dry=(); shift
    for k in "$@"; do keep+=("$(scout_cause "$k")"); done
    [[ -z "${SCOUT_DRY:-}" ]] || dry=(--dry-run)
    "$SCOUT_NOTES" ptask agent-runtime --owner agent retire --origin "$SCOUT_NAME" --within "$(scout_cause "$prefix")" --keep "${keep[@]}" "${dry[@]}" </dev/null ||
        scout_bad="${scout_bad:+$scout_bad, }the cleared rows were not all retired"
}

# scout_tally <noun>: this pass's counts in words, as "2 lint row(s) filed or already open, 3 sent to intake ...".
scout_tally() {
    echo "$scout_sent $1 row(s) filed or already open, $scout_inboxed sent to intake (inbox-triage files each or keeps it as an improvement), $scout_kept kept as improvements, $scout_held held by the board's intake"
}

# scout_report VERDICT WORDS: this pass's outcome under agentctl (the nightly-measure step), which reads a
# step that declares none as STALLED; SCOUT_DRY declares nothing. The caller sources agent-proof.sh.
scout_report() { [[ -n "${SCOUT_DRY:-}" ]] || proof_runner_outcome "$@"; }
# Rust or bash: Rust: scouts that join catalogs and file, dedupe and retire board rows | carried by: outbox: the board scouts in Rust | system: notes
