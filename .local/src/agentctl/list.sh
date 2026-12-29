# shellcheck shell=bash disable=SC2154,SC2034 # confs, call_last and held_by are cmd_list's maps, declared and read in agentctl
# agentctl list's rows: the runners hold lead, each runner's STATE, LAST and NEXT, and for a lane whose lease
# another machine holds, the holder's (and `list --rows`, what a holder answers). Sourced by .local/bin/agentctl,
# which defines confs, call_last and held_by (cmd_list's maps), the conf and systemd readers these call, and fmt_dur.

# list_hold_lead <name>... -> while a runners hold stands, its line and the CRITICAL runners among
# <name>s that still start through it, and the HOLD_SELF ones that read it themselves; nothing while none does.
list_hold_lead() {
    local held n crit=() self=()
    held=$(runners_held) || return 0
    printf '%s - no oneshot runner starts until: kblab hold release %s\n' "$held" "$(runners_held_res "$held")"
    for n in "$@"; do
        [ "$(agent_field "$n" CRITICAL)" = yes ] && crit+=("$n")
        [ "$(agent_field "$n" HOLD_SELF)" = yes ] && self+=("$n")
    done
    [ "${#crit[@]}" -eq 0 ] || printf 'still starting (CRITICAL=yes): %s\n' "${crit[*]}"
    [ "${#self[@]}" -eq 0 ] || printf 'still starting, reading the hold itself (HOLD_SELF=yes): %s\n' "${self[*]}"
}

# _list_call_last: when cmd_list's confs hold a KIND=call agent, fill its call_last map with
# "<at><TAB><verdict>" per agent from the newest calls.jsonl row by `at` (local ISO time, so a
# string compare orders it, as budget_spent reads it). A KIND=call agent writes no last-outcome:
# its caller runs it, and each call is one line in calls.jsonl (lib/calls.sh; ar-7877). The
# verdict is OK, ERROR (exit 0 with is_error) or EXIT <code>. A line that is not JSON is skipped,
# so one torn append does not blank every call agent's LAST.
_list_call_last() {
    local lib n at verdict any=''
    for n in "${!confs[@]}"; do
        [ "$(kv_get KIND <<<"${confs[$n]}")" = call ] && { any=1; break; }
    done
    [ -n "$any" ] || return 0
    lib="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../agent-run/lib"
    # shellcheck source=../agent-run/lib/calls.sh
    . "$lib/calls.sh"
    [ -r "$AGENTCTL_CALLS" ] || return 0
    while IFS=$'\t' read -r n at verdict; do
        call_last[$n]="$at"$'\t'"$verdict"
    done < <(jq -Rrn '
        reduce (inputs | fromjson? | select(type == "object" and (.agent | type) == "string" and (.at | type) == "string")) as $c
          ({}; if $c.at >= (.[$c.agent].at // "") then .[$c.agent] = {at: $c.at, exit: $c.exit, err: $c.is_error} else . end)
        | to_entries[]
        | [.key, .value.at,
           (if .value.exit == 0 and .value.err != true then "OK" elif .value.exit == 0 then "ERROR"
            else "EXIT \(.value.exit // "?")" end)]
        | @tsv' "$AGENTCTL_CALLS")
}

# _list_last <name> <kind> <now> -> the LAST column: "<verdict> <age>", or "-" with none. A call
# agent's comes from call_last (a verdict alone when its `at` does not parse), any other's from
# its last-outcome file.
_list_last() {
    local at verdict t out
    if [ "$2" = call ]; then
        [ -n "${call_last[$1]:-}" ] || { printf -; return 0; }
        IFS=$'\t' read -r at verdict <<<"${call_last[$1]}"
        t=$(date -d "$at" +%s 2>/dev/null) || { printf '%s' "$verdict"; return 0; }
        [ "$t" -le "$3" ] || t=$3
        printf '%s %s' "$verdict" "$(fmt_dur $(( $3 - t )))"
        return 0
    fi
    out=$(_outcome_file "$1")
    [ -s "$out" ] || { printf -; return 0; }
    printf '%s %s' "$(head -c 12 "$out")" "$(fmt_dur $(( $3 - $(stat -c %Y "$out") )))"
}

# AGENTCTL_HOLDER_READ_S: seconds `agentctl list` waits on a lease holder's rows over ssh before it says the
# holder did not answer; well inside a person's wait, and the holder's own list takes about a second.
AGENTCTL_HOLDER_READ_S=20

# _list_holder_rows: for each lease a singleton conf here names that another machine holds, its holder's
# STATE, LAST and NEXT for those lanes (`agentctl list --rows` on the holder, through fleet-host-run, one read
# per holder) into held_by[<name>] ("<state>\t<last>\t<next>"), and one lead line per such lease saying whose
# rows they are. The lane's runs, outcomes and timer are the holder's; this machine's copy is its last tenure's,
# days old after a handover (the workstation, 2026-12-07, ar-7982). A holder that gives no rows reads `unread`,
# never this machine's copy; each read waits up to AGENTCTL_HOLDER_READ_S, so two silent holders hold a list
# twice that. No holder known shows this machine's rows under a line saying so, as fleet-bench's
# fleet-bench pipeline-read (chain_run.rs steps_record) reads its record here; no fleet-lease (a Mac) reads every row here.
_list_holder_rows() {
    local n l rc holder got line
    declare -A members=() rows=() answered=()
    for n in "${!confs[@]}"; do
        [ "$(kv_get SCOPE <<<"${confs[$n]}")" != singleton ] || members[$(kv_get LEASE <<<"${confs[$n]}")]+=" $n "
    done
    for l in "${!members[@]}"; do
        rc=0; fleet-lease held --lease "$l" >/dev/null 2>&1 || rc=$?
        holder='' got=''
        [ "$rc" != 1 ] || holder=$(fleet-lease holder --lease "$l" 2>/dev/null) || holder=''
        # A holder named for this machine is its own lapsed record: no holder is known.
        [ "$holder" != "${FLEET_HOST:-${HOSTNAME%%.*}}" ] || holder=''
        if [ -z "$holder" ]; then
            [ "$rc" = 1 ] || [ "$rc" = 2 ] || continue
            printf '%s lease: no holder known (fleet-lease status --lease %s), so its singleton lanes show this machine'"'"'s own rows\n' "$l" "$l"
            continue
        fi
        if [ -z "${answered[$holder]:-}" ]; then
            answered[$holder]=no
            rows[$holder]=$(timeout -k 2 "$AGENTCTL_HOLDER_READ_S" fleet-host-run "$holder" agentctl list --rows 2>/dev/null) &&
                [[ "${rows[$holder]}" == *$'\t'* ]] && answered[$holder]=yes
        fi
        if [ "${answered[$holder]}" = yes ]; then
            got=${rows[$holder]}
            printf '%s lease: its singleton lanes run on %s; their rows are read there\n' "$l" "$holder"
        else
            printf '%s lease: %s holds it and gave no rows (no answer, or an agentctl with no list --rows), so its singleton lanes read unread\n' "$l" "$holder"
        fi
        for n in ${members[$l]}; do printf -v "held_by[$n]" 'unread\t-\t-'; done
        while IFS= read -r line; do
            n=${line%%$'\t'*}
            if [ -n "$n" ] && [[ "${members[$l]}" == *" $n "* ]]; then printf -v "held_by[$n]" '%s' "${line#*$'\t'}"; fi
        done <<<"$got"
    done
    return 0
}

# cmd_list_rows: `agentctl list --rows`, one "<name>\t<state>\t<last>\t<next>" line per runner whose conf
# loads, this machine's own: what a peer's _list_holder_rows reads of the lanes this machine's lease runs.
cmd_list_rows() {
    local name conf now
    declare -A confs=() call_last=()
    now=$(date +%s)
    while IFS= read -r name; do
        if conf=$(load_agent "$name" 2>/dev/null); then confs[$name]=$conf; fi
    done < <(list_agent_names)
    _list_call_last
    for name in "${!confs[@]}"; do printf '%s\t%s\n' "$name" "$(_list_row "$name" "${confs[$name]}" "$now")"; done
}

# _list_row <name> <conf> <now> -> "<state>\t<last>\t<next>": this machine's own STATE, LAST and NEXT for one runner.
_list_row() {
    local state next
    state=$(unit_state "$1")
    case "$state" in active) state=running ;; inactive|"") state=idle ;; esac
    if [ "$(kv_get KIND <<<"$2")" = call ]; then state=call; fi
    if [ "$(kv_get ENABLED <<<"$2")" = no ] && [ "$state" != running ]; then state=off; fi
    next=$(unit_next_run "$1")
    printf '%s\t%s\t%s\n' "$state" "$(_list_last "$1" "$(kv_get KIND <<<"$2")" "$3")" "${next:--}"
}
# Rust or bash: Bash: glue, runs outside programs or our tools as programs, with no store logic | carried by: stays | system: dispatch
