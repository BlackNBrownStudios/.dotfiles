# shellcheck shell=bash
# claude-acct lib/park.sh: Moving a live session to another account: park, unpark, move and trust, with the process and pane inspection, the refusals, the park ledger and the resume prompt.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ppid_of <pid> -- the fourth field of stat, read after the comm, which may hold spaces
ppid_of() {
    local st
    st=$(cat "$PROC/$1/stat" 2>/dev/null) || return 1
    st="${st##*) }"
    printf '%s' "$st" | cut -d' ' -f2
}

# descends <pid> <ancestor> -- the process is the ancestor or runs somewhere under it
descends() {
    local p="$1" n
    for ((n = 0; n < 16; n++)); do
        [[ "$p" == "$2" ]] && return 0
        p=$(ppid_of "$p") || return 1
        [[ -n "$p" && "$p" != 0 && "$p" != 1 ]] || return 1
    done
    return 1
}

# name_of <dir> -> the account's name in the accounts file, or the dir itself
name_of() {
    local name dir
    while IFS=$'\037' read -r name dir; do
        [[ "$dir" == "$1" ]] && { printf '%s' "$name"; return; }
    done < <(accounts)
    printf '%s' "${1:-default}"
}

# carry_flags <pid> -> the CARRY_* flags from its command line, shell-quoted
carry_flags() {
    local -a argv out=()
    local i a f
    mapfile -d '' -t argv < "$PROC/$1/cmdline" 2>/dev/null || return 0
    for ((i = 1; i < ${#argv[@]}; i++)); do
        a="${argv[i]}"
        for f in "${CARRY_BARE[@]}"; do [[ "$a" == "$f" ]] && out+=("$a"); done
        for f in "${CARRY_VALUE[@]}"; do
            if [[ "$a" == "$f" && -n "${argv[i+1]:-}" ]]; then out+=("$a" "${argv[i+1]}"); ((i++))
            elif [[ "$a" == "$f="* ]]; then out+=("$f" "${a#*=}"); fi
        done
    done
    ((${#out[@]})) && printf '%q ' "${out[@]}"
    return 0
}

# hold_refusal <verb> <status> <stop shells 0|1> -> why this session's claude must not exit
#   now, or nothing (exit 1) when it may
# A session with background shells exits only with --stop-shells. The /exit dialog's other
# way out, "Move to background", forks the conversation into a `claude daemon` session that
# stays on the old account: a second agent in the same worktree once that account resets,
# and on 2026-10-29 it did not keep agent-35's shell alive either.
hold_refusal() {
    case "$2" in
        busy)    echo "busy mid-turn; $1 it once the turn ends"; return 0 ;;
        waiting) echo "waiting in a permission or question dialog; answer it first"; return 0 ;;
        shell)   [[ "${3:-0}" == 1 ]] || { echo "background shells are running; $1 it once they finish, or pass --stop-shells to stop them"; return 0; } ;;
        idle) ;;
        *)       echo "unknown session status '${2:-none}'"; return 0 ;;
    esac
    return 1
}

# refusal <status> <from dir> <to dir> <score> <name> <note> <stop shells 0|1> [chosen]
#   -> why this session must not move, or nothing (exit 1) when it may: hold_refusal, then
#   whether the account it would move to has room for it. That account is the best one, or
#   with `chosen` set, the one --to named.
refusal() {
    hold_refusal move "$1" "${7:-0}" && return 0
    if [[ -n "${8:-}" ]]; then
        if [[ -z "$4" ]]; then echo "no usage data for $5, so it is not known to have room"; return 0; fi
        if awk -v s="$4" 'BEGIN { exit !(s >= 100) }'; then echo "$5 has no room ($6)"; return 0; fi
        if [[ "$2" == "$3" ]]; then echo "already on $5 ($6)"; return 0; fi
        return 1
    fi
    if [[ -z "$4" ]]; then echo "no usage data, so no account is known to have room"; return 0; fi
    if awk -v s="$4" 'BEGIN { exit !(s >= 100) }'; then
        echo "no account has room (the best is $5: $6)"; return 0
    fi
    if [[ "$2" == "$3" ]]; then echo "already on $5, the account with the most room ($6)"; return 0; fi
    return 1
}

# shell_kind <command> -> local, remote or other. local is a gate, suite or Unity run on this
# machine: stopping it throws the run away. remote is a wait on GitHub (`gh-run-wait`, `gh run
# watch`, `gh pr checks --watch`, an `until ... gh ...; do sleep` loop): the run goes on without it,
# and a resumed session re-checks it in one call. A command that is both is local.
shell_kind() {
    local re_local='(^|[^[:alnum:]_.-])(ci-gate|suite|run)\.sh([^[:alnum:]_.-]|$)|(^|[/[:space:]])Unity([[:space:]]|$)|-batchmode'
    local re_loop='(^|[;&|({[:space:]])(until|while)[[:space:]].*gh[[:space:]].*;[[:space:]]*do[[:space:]].*sleep'
    local re_waiter='(^|[^[:alnum:]_.-])gh-run-wait([^[:alnum:]_.-]|$)'
    if [[ "$1" =~ $re_local ]]; then echo local
    elif [[ "$1" =~ $re_waiter || "$1" =~ gh[[:space:]]+run[[:space:]]+watch || "$1" =~ $re_loop ||
            ( "$1" =~ gh[[:space:]]+pr[[:space:]]+checks && "$1" == *--watch* ) ]]; then echo remote
    else echo other; fi
}

# shells_refusal <bg_shells lines> -> why park must not stop these shells, or nothing (exit 1)
# when every one is a remote wait. A local run is named first: it is the costly one to lose.
shells_refusal() {
    local kind pid cmd
    for kind in local other; do
        while read -r pid cmd; do
            [[ -n "$pid" && "$(shell_kind "$cmd")" == "$kind" ]] || continue
            if [[ "$kind" == local ]]; then
                echo "a local gate or suite is running ($pid: ${cmd:0:80}); stopping it throws the run away, so park it once the run ends"
            else
                echo "a background shell is not a remote wait ($pid: ${cmd:0:80}); park it once it ends"
            fi
            return 0
        done <<< "$1"
    done
    return 1
}

# dialog_choice <screen> -> the number of /exit's "Exit and stop tasks" option
dialog_choice() {
    grep -oE '([0-9])\. Exit and stop tasks' <<< "$1" | awk 'NR==1' | cut -c1
}

# bg_shells <pid> -> "pid  command" for each background shell that claude runs: a child
# shell sourcing one of its shell snapshots, the way the Bash tool starts a command. The whole
# command, since shell_kind reads its tail; a listing cuts it.
bg_shells() {
    local f st c
    for f in "$PROC"/[0-9]*/stat; do
        { read -r st < "$f"; } 2>/dev/null || continue   # a process may end mid-scan
        st="${st##*) }"; st="${st#* }"
        [[ "${st%% *}" == "$1" ]] || continue
        c=$(tr '\0' ' ' < "${f%/stat}/cmdline" 2>/dev/null)
        [[ "$c" == *shell-snapshots* ]] || continue
        [[ "$c" == *"eval '"* ]] && c="${c#*eval \'}"
        f="${f%/stat}"
        printf '%s  %s\n' "${f##*/}" "$c"
    done
}

# find_claude <server> <session> [window] [pane] -> "pid US pane US pane_pid US registry file US
# window index" for each live claude in the session's panes (only that window's, by index or
# name, or only that pane, when given): one whose registered pid is the pane's process or under it.
find_claude() {
    local pane ppid widx wname f pid
    while read -r pane ppid widx wname; do
        [[ -z "${4:-}" || "$pane" == "$4" ]] || continue
        [[ -z "${3:-}" || "$widx" == "$3" || "$wname" == "$3" ]] || continue
        for f in "$REGISTRY"/*.json; do
            [[ -f "$f" ]] || continue
            pid=$(jq -r '.pid // empty' "$f" 2>/dev/null)
            [[ -n "$pid" && -d "$PROC/$pid" ]] || continue
            descends "$pid" "$ppid" || continue
            printf '%s\037%s\037%s\037%s\037%s\n' "$pid" "$pane" "$ppid" "$f" "$widx"
        done
    done < <(tmux -L "$1" list-panes -s -t "=$2:" -F '#{pane_id} #{pane_pid} #{window_index} #{window_name}' 2>/dev/null)
}

# has_window <server> <session> <window> -- the session has that window, by index or name
has_window() {
    tmux -L "$1" list-windows -t "=$2:" -F '#{window_index} #{window_name}' 2>/dev/null |
        awk -v w="$3" '{ i = $1; sub(/^[^ ]* /, ""); if (i == w || $0 == w) f = 1 } END { exit !f }'
}

# pane_session <server> <pane id> -> the tmux session that pane is in; fails when the server has
# no such pane
pane_session() {
    local s
    s=$(tmux -L "$1" display-message -p -t "$2" '#{session_name}' 2>/dev/null) && [[ -n "$s" ]] && printf '%s' "$s"
}

# await <what> <command...> -- run the command every MOVE_POLL seconds until it succeeds
await() {
    local what="$1" end=$(( $(date +%s) + MOVE_TIMEOUT ))
    shift
    until "$@" > /dev/null; do
        (( $(date +%s) >= end )) && { echo "claude-acct: timed out after ${MOVE_TIMEOUT}s waiting for $what" >&2; return 1; }
        sleep "$MOVE_POLL"
    done
}

exited() {
    [[ -d "$PROC/$3" ]] || return 0
    [[ "$4" == 1 ]] || return 1
    local n
    n=$(dialog_choice "$(tmux -L "$1" capture-pane -p -t "$2" 2>/dev/null)")
    [[ -n "$n" ]] || { EXIT_ANSWERED=""; return 1; }
    [[ "$EXIT_ANSWERED" != "$3" ]] && tmux -L "$1" send-keys -t "$2" "$n" && EXIT_ANSWERED=$3
    return 1
}

trust_step() {
    local screen
    screen=$(tmux -L "$1" capture-pane -p -t "$2" 2>/dev/null)
    grep -qF 'Yes, I trust this folder' <<<"$screen" || return 1
    leave_mode "$1" "$2" || return 0
    if grep -qE "$TRUST_CURSOR *Yes, I trust this folder" <<<"$screen"; then
        tmux -L "$1" send-keys -t "$2" Enter
    else
        tmux -L "$1" send-keys -t "$2" Down
    fi
}

# resumed <session id> <old pid> <to dir> -- a new claude registered that session id on the
# target account; prints "pid status" for it
# resumed_or_trusted <server> <pane> <resumed args...> -- resumed, stepping through the folder
# trust prompt on the way. The same conversation already ran in that folder on its old account,
# so the trust carries over.
resumed_or_trusted() {
    local server="$1" pane="$2"
    shift 2
    resumed "$@" && return 0
    trust_step "$server" "$pane"
    return 1
}

# ready_or_trusted <server> <pane> <ready text> -- the pane shows <ready text> and no trust
# prompt; a trust prompt gets its next step.
ready_or_trusted() {
    trust_step "$1" "$2" && return 1
    tmux -L "$1" capture-pane -p -t "$2" 2>/dev/null | grep -qF -- "$3"
}

# cmd_trust <server> <pane> <ready text> -- for a launcher that started a claude in a fresh
# folder (fleet-dispatch start): wait for it, answering the trust prompt once.
cmd_trust() {
    (($# == 3)) || { echo "usage: claude-acct trust <server> <pane> <ready text>" >&2; return 2; }
    await "claude in $1 $2 to show \"$3\"" ready_or_trusted "$1" "$2" "$3"
}

resumed() {
    local f pid
    for f in "$REGISTRY"/*.json; do
        [[ -f "$f" ]] || continue
        [[ "$(jq -r '.sessionId // empty' "$f" 2>/dev/null)" == "$1" ]] || continue
        pid=$(jq -r '.pid // empty' "$f")
        [[ -n "$pid" && "$pid" != "$2" && -d "$PROC/$pid" ]] || continue
        [[ "$(config_dir_of "$pid")" == "$3" ]] || continue
        printf '%s %s\n' "$pid" "$(jq -r '.status // "-"' "$f")"
        return 0
    done
    return 1
}

# park_lock <tmux session> -- one park, move or unpark of a session's ledgers at a time, held on
# fd PARK_FD until park_unlock or exit. fleet-dispatch's preempt and its unpark, fleet-shepherd's
# budget park, fleet-pace and the human each decide from their own read of the pane; two at once
# would type two resumes into one pane. A holder runs at most two awaits (a move), so a wait of
# three sees its result; past that the caller is refused. A dot file, so ledger readers skip it.
park_lock() {
    park_unlock
    mkdir -p "$PARKED" && exec {PARK_FD}>"$PARKED/.lock.$1" || { refuse "cannot write to $PARKED"; return; }
    flock -w "$((3 * MOVE_TIMEOUT))" "$PARK_FD" && return 0
    park_unlock
    refuse "another park or unpark of $1 still runs after $((3 * MOVE_TIMEOUT))s; try again once it ends"
}

park_unlock() { [[ -z "${PARK_FD:-}" ]] || exec {PARK_FD}>&-; PARK_FD=""; }

# record <ledger key> <what happened> [parked|unparked <session id>] -- park, move and unpark
# change the fleet the way a hold does, so each pages low with a `park: <session>` title, as
# agent-hold does with `hold:` and `go:`, and writes a line on the audit log, which keeps the
# history (the ledger is removed on unpark). With an action it is also a dispatch step on the
# notes ingest record, under the queue item that session works, so `notes log --item` shows the
# stop and the resume.
record() {
    local by="" item="" action=park.dropped
    [[ -n "${TMUX:-}" ]] && by=$(tmux display-message -p '#S' 2>/dev/null)
    [[ -n "${3:-}" ]] && action="session.$3"
    agent-notify -p low -t "park: $1" "$2 (by ${by:-${PWD##*/}})" >/dev/null 2>&1 || true
    audit_append "${by:-${PWD##*/}}" "$action" "$1" ok "$2"
    [[ -n "${3:-}" ]] || return 0
    [[ -n "${4:-}" ]] && item=$(agent-queue mine --sid "$4" --newest 2>/dev/null)
    chain_event dispatch "$3" "-" "$2" --item "$item" --why "$1" --by claude-acct
}

# ledger_get <file> <key> -> that key's value in a park ledger (one key=value per line)
ledger_get() { sed -n "/^$2=/{s///p;q;}" "$1" 2>/dev/null; }

# ledger_session <file> -> the tmux session a park ledger is filed under (a window key is session:%pane)
ledger_session() { local s b="${1##*/}"; s=$(ledger_get "$1" session); printf %s "${s:-${b%%:*}}"; }

# refuse <why...> -- one line naming the caller's $verb and its target ($what, else $session), exit 1
refuse() { echo "claude-acct: $verb ${what:-$session}: $*" >&2; return 1; }

# split_target <target> -> "server US session US window US pane" from [server/]session[:window]
# or [server/]%pane; fails on anything else
split_target() {
    local t="$1" srv="" ses="" win="" pane=""
    if [[ "$t" == */* ]]; then srv="${t%%/*}"; t="${t#*/}"; [[ -n "$srv" ]] || return 1; fi
    [[ -n "$t" && "$t" != */* ]] || return 1
    if [[ "$t" == %* ]]; then
        [[ "$t" =~ ^%[0-9]+$ ]] || return 1
        pane="$t"
    elif [[ "$t" == *:* ]]; then
        ses="${t%%:*}" win="${t#*:}"
        [[ -n "$ses" && -n "$win" && "$win" != *:* ]] || return 1
    else
        ses="$t"
    fi
    printf '%s\037%s\037%s\037%s\n' "$srv" "$ses" "$win" "$pane"
}

# resume_prompt <move|a park ledger's why> <from name> <to name> <status> [pr ref] -> what the resumed session is told
resume_prompt() {
    local p old="the $2 Claude account" why="$2 is out of usage"
    if [[ "$1" == move ]]; then
        [[ "$2" == "$GATEWAY_FROM" ]] && { old="the Lazer gateway"; why="the gateway refused it on budget"; }
        p="This session was moved from $old to $3, because $why. Nothing else changed: same conversation, same worktree. Pick up where you left off."
        [[ "$4" == shell ]] && p+=" The move stopped your background shells: restart any you still need."
    else
        local cause="to save Claude usage: its claude exited while it waited"
        [[ "$1" == preempt ]] && cause="so an urgent queue item could take its run unit: its claude exited at the end of a turn"
        [[ "$1" == budget ]] && cause="at a budget checkpoint, its queue item past its budget: its claude exited at the end of a turn, and it now runs one more budget before the next"
        [[ "$1" == human ]] && cause="by the human (the hub's Park)"
        [[ "$1" == pr ]] && cause="waiting on ${5:-its PR}: its claude exited while that PR's checks or merge were pending"
        p="This session was parked $cause, and it is now resumed on the $3 account. Same conversation, same worktree."
        # The event that woke it (unpark --event, fleet-dispatch unpark_pr_waits) is its next step.
        if [[ "$1" == pr && "${6:-}" == merged ]]; then p+=" Your PR${5:+ $5} merged: settle what the landing leaves (its record, the plan's Results) and wind down."
        elif [[ "$1" == pr && "${6:-}" == red ]]; then p+=" Your PR${5:+ $5} is red: fix-ci on it."
        elif [[ "$1" == pr && "${6:-}" == closed ]]; then p+=" Your PR${5:+ $5} was closed without a merge: find out why before you carry on."
        elif [[ "$1" == pr ]]; then p+=" Re-read ${5:-that PR}'s checks and merge state before you carry on."
        else p+=" Whatever you were waiting on (CI, a PR, a review, a hold) may have moved while you were parked, so re-check it before you carry on."; fi
        [[ "$4" == shell ]] && p+=" Parking stopped your background waits: check what they watched directly instead of restarting them."
    fi
    printf '%s' "$p"
}

# launch_env <cwd> [item] -> the launch-line prefix for a claude that is its pane's own process, which
# runs no rc file: its queue item, then claude-telemetry.sh's claude_launch_env. Says so on stderr when
# it cannot build one.
launch_env() {
    local f="$HOME/.config/shared-hooks/claude-telemetry.sh" env
    [[ -z "${2:-}" ]] || printf 'AGENT_QUEUE_ITEM=%q ' "$2"
    # shellcheck disable=SC2016
    env=$(cd "$1" 2>/dev/null && AGENT_QUEUE_ITEM=${2:-} bash -c '. "$1" >/dev/null && claude_launch_env' _ "$f") ||
        { echo "claude-acct: no launch env from $f; the resume exports no telemetry" >&2; return 0; }
    printf '%s' "$env"
}

# resume_cmd <direct 0|1> <cwd> <to dir> <claude ... --resume <id>> <prompt> [item] -> the command
# that resumes the session on that account: run as the pane's process, with launch_env, when direct,
# typed into the pane's shell (after a cd) when not
resume_cmd() {
    local c
    # The token goes straight before claude, so launch_env's `env -u CLAUDE_CODE_OAUTH_TOKEN` (which
    # drops an inherited one) comes first and does not drop this one.
    c="$(cmd_token_prefix "$3")$4 $(printf %q "$5")"
    [[ "$1" == 1 ]] && c="$(launch_env "$2" "${6:-}")$c"
    if [[ -n "$3" ]]; then c="CLAUDE_CONFIG_DIR=$(printf %q "$3") $c"
    else c="env -u CLAUDE_CONFIG_DIR $c"; fi
    [[ "$1" == 1 ]] || c="cd $(printf %q "$2") && $c"
    printf '%s' "$c"
}

# drop_legacy_ledgers -- drop each legacy session:window_index park ledger (written before #2116 keyed
# a window ledger by pane id, so its pane id is a tmux restart old) that can no longer be resumed: its
# worktree is gone, or its tmux session now hosts a different live claude (a recycled session name).
# Every ledger made since is keyed session or session:%pane, so none of those is touched.
drop_legacy_ledgers() {
    local f key server session sid cwd reg why resume
    for f in "$PARKED"/*:*; do
        [[ -f "$f" ]] || continue
        key="${f##*/}"
        [[ "$key" == *:%* ]] && continue
        server=$(ledger_get "$f" server); session=$(ledger_get "$f" session); sid=$(ledger_get "$f" session_id)
        cwd=$(ledger_get "$f" cwd); resume=$(ledger_get "$f" resume); why=""
        if [[ -n "$cwd" && ! -d "$cwd" ]]; then
            why="its worktree $cwd is gone"
        elif [[ -n "$server" && -n "$session" && -n "$sid" ]]; then
            # another claude is live there and none is this ledger's own session
            local other=0 own=0
            while IFS=$'\037' read -r _ _ _ reg _; do
                if [[ "$(jq -r '.sessionId // empty' "$reg" 2>/dev/null)" == "$sid" ]]; then own=1; else other=1; fi
            done < <(find_claude "$server" "$session")
            ((other && !own)) && why="its tmux session now hosts another claude"
        fi
        [[ -n "$why" ]] || continue
        rm -f "$f"
        echo "claude-acct: dropped the legacy ledger $key: $why; session $sid was: $resume" >&2
        audit_append "${PWD##*/}" park.dropped "$key" ok "dropped legacy ledger: $why; session $sid, $resume"
    done
    return 0
}

# park_arg_ok <verb> <flag> <value> -- park's own flag: for park only, and the value of --why, --for (a
# lowercase word) or --pr (<owner>/<repo>#<N>)
park_arg_ok() {
    [[ "$1" == park ]] || { echo "claude-acct: $1: $2 is for park" >&2; return 1; }
    local re='^[a-z0-9][a-z0-9._-]*$' need="a lowercase word"
    [[ "$2" != --pr ]] || { re='^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+$'; need="<owner>/<repo>#<N>"; }
    [[ "$3" =~ $re ]] || { echo "claude-acct: $1: $2 needs $need" >&2; return 1; }
}

# park_parse_args <flags and target...> -- park_flow's command line, read into its locals what, server, dry, stop, to_name, reason,
# for_item, pr and cancel_ci; reads its verb. 2 on a bad flag, a second target or none.
park_parse_args() {
    while (($#)); do
        case "$1" in
            --server) [[ -n "${2:-}" ]] || { echo "claude-acct: $verb: --server needs a value" >&2; return 2; }
                      server="$2"; shift 2 ;;
            --to) [[ "$verb" == move ]] || { echo "claude-acct: $verb: --to is for move" >&2; return 2; }
                  [[ -n "${2:-}" ]] || { echo "claude-acct: $verb: --to needs an account name" >&2; return 2; }
                  to_name="$2"; shift 2 ;;
            --why|--for|--pr)
                park_arg_ok "$verb" "$1" "${2:-}" || return 2
                case "$1" in --why) reason="$2" ;; --for) for_item="$2" ;; *) pr="$2" ;; esac
                shift 2 ;;
            --dry-run|--stop-shells|--cancel-ci) case "$1" in --dry-run) dry=1 ;; --stop-shells) stop=1 ;; *) cancel_ci=1 ;; esac; shift ;;
            -*) echo "claude-acct: $verb: unknown flag '$1'" >&2; return 2 ;;
            *) [[ -z "$what" ]] || { echo "claude-acct: $verb: one session at a time" >&2; return 2; }
               what="$1"; shift ;;
        esac
    done
    [[ -n "$what" ]] || { echo "claude-acct: $verb: name the tmux session, window or pane to $verb" >&2; return 2; }
}

# park_resolve_target -- park_flow's target split into server, session, window and pane_t, the PR and --to checks done, and to_dir
# set to the --to account's dir. 2 on any refusal (its message is on stderr).
park_resolve_target() {
    local srv
    pr_park_ok "$verb" "$reason" "$pr" "$cancel_ci" || return
    srv=$(split_target "$what") ||
        { echo "claude-acct: $verb: '$what' is not [server/]session[:window] or a pane id" >&2; return 2; }
    IFS=$'\037' read -r srv session window pane_t <<< "$srv"
    if [[ -n "$srv" ]]; then
        [[ -z "$server" || "$server" == "$srv" ]] || { echo "claude-acct: $verb: '$what' names server $srv, --server $server" >&2; return 2; }
        server="$srv"
    fi
    [[ "$verb" == park && "$dry" == 0 ]] && drop_legacy_ledgers
    if [[ -n "$to_name" ]]; then
        local n d known=0
        while IFS=$'\037' read -r n d; do
            [[ "$n" == "$to_name" ]] && { known=1; to_dir="$d"; }
        done < <(accounts)
        ((known)) || { echo "claude-acct: $verb: no account '$to_name' in $CONF (have: $(accounts | cut -d$'\037' -f1 | paste -sd' '))" >&2; return 2; }
    fi
}

# park_find_server -- park_flow's server, found when --server did not name it, and its session (a pane's), checked to exist.
# 1 once refused.
park_find_server() {
    if [[ -z "$server" ]]; then
        local s found=()
        while read -r s; do
            if [[ -n "$pane_t" ]]; then pane_session "$s" "$pane_t" > /dev/null && found+=("$s")
            else tmux -L "$s" has-session -t "=$session" 2>/dev/null && found+=("$s"); fi
        done < <(tmux_servers_all)
        case ${#found[@]} in
            0) [[ -n "$pane_t" ]] && { refuse "no tmux server has that pane"; return; }
               refuse "no tmux server has that session"; return ;;
            1) server="${found[0]}" ;;
            *) refuse "on servers ${found[*]}; pass --server"; return ;;
        esac
    fi
    if [[ -n "$pane_t" ]]; then
        session=$(pane_session "$server" "$pane_t") || { refuse "no such pane on server $server"; return; }
    fi
    tmux -L "$server" has-session -t "=$session" 2>/dev/null || { refuse "no such session on server $server"; return; }
    if [[ -n "$window" ]] && ! has_window "$server" "$session" "$window"; then
        refuse "no window $window in session $session on server $server"; return
    fi
}

# park_locate_claude -- take the lock (not on --dry-run) and find the one live claude of the target: pid, pane, pane_pid, reg
# and win, and the ledger key (park_flow's key and what). 1 once refused.
park_locate_claude() {
    # Every check from here reads the pane and the ledger as they are under the lock.
    ((dry)) || park_lock "$session" || return
    # A session target's ledger is the session; a window or pane is one claude among others, so
    # its ledger is session:%pane, and only that window or pane is searched.
    local hits
    hits=$(find_claude "$server" "$session" "$window" "$pane_t")
    if [[ -z "$hits" ]]; then
        if [[ -z "$window$pane_t" && -f "$PARKED/$session" ]]; then
            refuse "no live claude in its panes: it is parked (claude-acct unpark $session)"; return
        fi
        refuse "no live claude in its panes"; return
    fi
    if (( $(wc -l <<< "$hits") > 1 )); then
        [[ -n "$window$pane_t" ]] && { refuse "more than one claude in that window; name the pane"; return; }
        refuse "more than one claude in its panes; name the window (${session}:N) or the pane"; return
    fi
    IFS=$'\037' read -r pid pane pane_pid reg win <<< "$hits"
    key="$session"
    if [[ -n "$window$pane_t" ]]; then
        [[ -n "$win" ]] || { refuse "cannot read the window index of pane $pane"; return; }
        # The pane id outlives a renumber; a window index does not, and keyed by it one pane
        # could be filed under two names, or two panes under one.
        key="$session:$pane"
    fi
    what="$key"
    # Pane ids restart with the tmux server, so a ledger that outlived a reboot can hold the
    # same key: it is another claude's resume, never overwritten.
    if [[ "$key" != "$session" && -f "$PARKED/$key" ]] && [[ "$(ledger_get "$PARKED/$key" session_id)" != "$(jq -r '.sessionId // empty' "$reg")" ]]; then
        refuse "ledger $PARKED/$key holds another session; unpark it or delete it first"; return
    fi
}

# park_check_refusals -- read the claude's registry entry into status, sid, cwd and from, and the move's target (name, to, note), and
# say why a park or move may not go ahead: shells holds its background shells. 1 once refused.
park_check_refusals() {
    local b score why
    status=$(jq -r '.status // empty' "$reg"); sid=$(jq -r '.sessionId // empty' "$reg"); cwd=$(jq -r '.cwd // empty' "$reg")
    [[ -n "$sid" && -d "$cwd" ]] || { refuse "its registry entry $reg has no session id or cwd"; return; }
    from=$(config_dir_of "$pid")
    # A claude-lazer pane (a dispatch start routed to Lazer, a `cl --lazer`) is on no account. A move
    # puts it on one on purpose; an unpark would do that unasked, so park refuses.
    if [[ -n "$(gateway_of "$pid")" ]]; then
        [[ "$verb" == move ]] || { refuse "it runs on the Lazer gateway, not an account; a resume would put it on one (claude-acct move does that on purpose)"; return; }
        from=$GATEWAY_FROM
    fi
    [[ "$status" == shell ]] && shells=$(bg_shells "$pid")
    if [[ "$verb" == move && -n "$to_name" ]]; then
        # The named account's own score line, the same numbers best() ranks.
        b=$(scores | awk -F'\037' -v n="$to_name" '$3 == n && !c++' | cut -d$'\037' -f2-)
        IFS=$'\037' read -r score name to note <<< "$b"
        name="$to_name" to="$to_dir"
        why=$(refusal "$status" "$from" "$to" "$score" "$name" "$note" "$stop" chosen)
    elif [[ "$verb" == move ]]; then
        b=$(best)
        IFS=$'\037' read -r score name to note <<< "$b"
        why=$(refusal "$status" "$from" "$to" "$score" "$name" "$note" "$stop")
    else
        why=$(hold_refusal park "$status" "$stop") || why=$(shells_refusal "$shells")
    fi
    if [[ -n "$why" ]]; then
        refuse "$why"
        [[ -n "$shells" ]] && cut -c1-100 <<< "$shells" | sed 's/^/  shell /' >&2
        return 1
    fi
    # A plain park (why=park, what a load hold or an agent asks for) or a pr park takes only a dispatched
    # session, whose claude carries AGENT_QUEUE_ITEM. A hand start is the human's work: a hold
    # lowers it (agent-hold lower) and never stops it. The human's own park is --why human (the hub's
    # Park), and budget and preempt keep their own rules. Why: 2026-11-18 13:42 a cpu hold parked
    # the human's hub windows, which read as /exit.
    if [[ "$verb" == park && ( "${reason:-park}" == park || "$reason" == pr ) ]] &&
        ! tr '\0' '\n' 2>/dev/null < "$PROC/$pid/environ" | grep -q '^AGENT_QUEUE_ITEM=.'; then
        refuse "it is a hand-started session (its claude has no AGENT_QUEUE_ITEM): a load hold lowers it with agent-hold lower, and a PR wait is a dispatched session's, never parks it; the human parks their own with --why human"
        return 1
    fi
}

# park_announce -- decide direct, base and item for the resume, and print the plan: what park_flow would do, or does.
park_announce() {
    [[ "$pid" == "$pane_pid" ]] && direct=1
    base="claude $(carry_flags "$pid")--resume $(printf %q "$sid")"
    # A shell that exported these would otherwise keep the resume on the gateway.
    [[ "$from" == "$GATEWAY_FROM" ]] && base="env -u ANTHROPIC_BASE_URL -u ANTHROPIC_AUTH_TOKEN $base"
    # The queue item a pane claude's launch line carried (fleet-dispatch's), for its respawn.
    ((direct)) && item=$(tr '\0' '\n' 2>/dev/null < "$PROC/$pid/environ" | sed -n 's/^AGENT_QUEUE_ITEM=//p' | awk 'NR==1')
    if [[ "$verb" == move ]]; then
        echo "claude-acct: move $key ($server $pane, claude $pid, $status) from $(name_of "$from") to $name ($note)"
    else
        echo "claude-acct: park $key ($server $pane, claude $pid, $status) on $(name_of "$from")"
    fi
    if ((direct)); then
        echo "  claude is the pane's own process: keep the pane on exit, respawn it in $cwd"
    else
        echo "  claude runs under the pane's shell: exit it and type the resume there"
    fi
    if [[ "$status" == shell ]]; then
        echo "  --stop-shells: answer /exit's dialog with 'Exit and stop tasks', stopping:"
        cut -c1-100 <<< "$shells" | sed 's/^/    /'
    fi
    if [[ "$verb" == move ]]; then
        echo "  then: $(resume_cmd "$direct" "$cwd" "$to" "$base" "$(resume_prompt move "$(name_of "$from")" "$name" "$status")" "$item")"
    else
        echo "  then: write $PARKED/$key${pr:+ (why=pr, pr=$pr)}${cancel_ci:+, cancel the CI runs of its branch no job has started}; claude-acct unpark $key resumes it with $base, on the account with room then"
    fi
}

# park_exit_claude -- write the ledger beside the live one, type /exit and wait for the claude to go, then move the ledger
# into place. 1 once refused (the pane left as it was).
park_exit_claude() {
    leave_mode "$server" "$pane" || { refuse "pane $pane is in a tmux mode that did not close, or its mode cannot be read; typed nothing"; return; }

    # Written beside the ledger and renamed into place once the claude is gone, so a reader
    # never sees half of one, and a claude that would not exit leaves none.
    local tmp
    if ! mkdir -p "$PARKED" || ! tmp=$(mktemp "$PARKED/.$key.XXXXXX"); then refuse "cannot write to $PARKED"; return; fi
    printf '%s\n' "session=$session" "server=$server" "target=$server/$session${win:+:$win}" "pane=$pane" \
        "direct=$direct" "pid=$pid" "session_id=$sid" "cwd=$cwd" "from=$from" "status=$status" \
        "why=${reason:-$verb}" "for=$for_item" "pr=$pr" "parked=$(date +%s)" "resume=$base" "item=$item" > "$tmp"

    # A fleet-dispatch pane closes with its claude, and with it the session, its @dispatch
    # label and the name its ledger is filed under; held open, it is respawned in place.
    ((direct)) && tmux -L "$server" set-option -p -t "$pane" remain-on-exit on
    tmux -L "$server" send-keys -t "$pane" Escape
    tmux -L "$server" send-keys -t "$pane" -l /exit
    tmux -L "$server" send-keys -t "$pane" Enter
    if ! await "claude $pid to exit" exited "$server" "$pane" "$pid" "$stop"; then
        rm -f "$tmp"
        tmux -L "$server" send-keys -t "$pane" Escape   # closes a dialog left open
        ((direct)) && tmux -L "$server" set-option -p -u -t "$pane" remain-on-exit
        refuse "claude $pid did not exit; look at the pane"; return
    fi
    mv -f "$tmp" "$PARKED/$key"
    return 0   # a failed mv is not a refusal: the caller goes on, as it always has
}

# park_flow <park|move> <target> [--server S] [--to <account>] [--why <reason>] [--for <slug>] [--pr <owner/repo#N>] [--stop-shells] [--cancel-ci] [--dry-run]
park_flow() {
    local verb="$1" what="" session="" window="" pane_t="" key="" server="" dry=0 stop=0 to_name="" to_dir="" reason="" for_item="" pr="" cancel_ci=""
    local pid pane pane_pid reg win status sid cwd from name to note shells="" direct=0 base item=""
    shift
    park_parse_args "$@" || return
    park_resolve_target || return
    park_find_server || return
    park_locate_claude || return
    park_check_refusals || return
    park_announce
    ((dry)) && return 0
    park_exit_claude || return
    if [[ "$verb" == park ]]; then
        park_unlock
        echo "claude-acct: parked $key: $PARKED/$key; claude-acct unpark $key resumes it"
        record "$key" "parked on $(name_of "$from") ($status)${reason:+, $reason}${for_item:+ for $for_item}${pr:+ $pr}" parked "$sid"
        [[ -z "$cancel_ci" ]] || park_cancel_ci "$PARKED/$key" || :   # it names any run left and the retry
        return 0
    fi
    unpark_ledger move "$PARKED/$key" "$to" "$name" "$note"
}

# unpark_ledger <verb> <ledger> [<to dir> <to name> <note>] -- resume the parked session in its
# pane, on that account or else the one best() names now, await it, then delete the ledger.
# A failure keeps the ledger, so `claude-acct unpark` can try again.
unpark_ledger() {
    local verb="$1" file="$2" what session server pane direct pid sid cwd from status why base item to name note b cmd got scope
    local created parked pr
    what="${file##*/}"
    [[ -f "$file" ]] || { refuse "not parked: no $file"; return; }
    session=$(ledger_session "$file")
    server=$(ledger_get "$file" server); pane=$(ledger_get "$file" pane); direct=$(ledger_get "$file" direct)
    pid=$(ledger_get "$file" pid); sid=$(ledger_get "$file" session_id); cwd=$(ledger_get "$file" cwd)
    from=$(ledger_get "$file" from); status=$(ledger_get "$file" status); why=$(ledger_get "$file" why)
    base=$(ledger_get "$file" resume); item=$(ledger_get "$file" item); pr=$(ledger_get "$file" pr)
    [[ -n "$server" && -n "$pane" && -n "$sid" && -n "$cwd" && -n "$base" ]] || { refuse "$file is missing a field"; return; }
    # claude finds a session by its folder, so with the worktree gone nothing can resume it; the
    # ledger would only fail every later unpark (and unpark --all). Checked before tmux, since
    # the worktree and its tmux session usually go together (wt done). The page and the
    # message carry the session id and resume command, so an unmounted folder is not a loss.
    if [[ ! -d "$cwd" ]]; then
        if [[ "$direct" == 1 ]] && tmux -L "$server" has-session -t "=$session" 2>/dev/null &&
            [[ "$(tmux -L "$server" display-message -p -t "$pane" '#{pane_dead}' 2>/dev/null)" == 1 ]]; then
            tmux -L "$server" kill-pane -t "$pane"
        fi
        rm -f "$file"; park_unlock
        echo "claude-acct: $verb $what: its worktree $cwd is gone, so session $sid cannot resume; dropped $file (it was: $base)" >&2
        record "$what" "dropped: worktree $cwd is gone; session $sid, $base"
        [[ "$verb" == move ]] && return 1
        return 0
    fi
    if (($# > 2)); then
        to="$3" name="$4" note="$5"
    elif b=$(best) && [[ -n "$b" ]]; then
        IFS=$'\037' read -r _ name to note <<< "$b"
    else
        to="" name=$(name_of "") note="no usage data"
    fi
    tmux -L "$server" has-session -t "=$session" 2>/dev/null ||
        { refuse "its tmux session is gone from server $server; resume it by hand in $cwd with $base"; return; }
    # A park keeps its pane, so a pane that is gone, or whose session was made after the park, is a
    # server restart: pane ids restart with it, and resuming into that id would reach a live window
    # (ar-2679; fleet-sessions park_pane_gone is the same test).
    created=$(tmux -L "$server" display-message -p -t "$pane" '#{session_created}' 2>/dev/null) ||
        { refuse "its pane $pane is gone from session $session since the server restarted; resume it by hand in $cwd with $base"; return; }
    parked=$(ledger_get "$file" parked)
    if [[ "$created" =~ ^[0-9]+$ && "$parked" =~ ^[0-9]+$ ]] && ((created > parked)); then
        refuse "its tmux session was made after the park, so pane $pane is not the parked one; resume it by hand in $cwd with $base"; return
    fi
    # A session ledger owns the session's panes; a window ledger only its own pane, since the
    # rest of a shared session runs other claudes.
    scope=""; [[ "$what" == *:* ]] && scope="$pane"
    [[ -z "$(find_claude "$server" "$session" "" "$scope")" ]] ||
        { refuse "a claude is already live in ${scope:-its panes}; delete $file if it is this session"; return; }
    cmd=$(resume_cmd "$direct" "$cwd" "$to" "$base" "$(resume_prompt "${why:-park}" "$(name_of "$from")" "$name" "$status" "$pr" "${UNPARK_EVENT:-}")" "$item")

    cmd_link
    if [[ "$direct" == 1 ]]; then
        tmux -L "$server" respawn-pane -t "$pane" -c "$cwd" "$cmd" || { refuse "respawn-pane failed; the pane is held open, dead"; return; }
        tmux -L "$server" set-option -p -u -t "$pane" remain-on-exit
    else
        leave_mode "$server" "$pane" ||
            { refuse "pane $pane is in a tmux mode that did not close, or its mode cannot be read; typed nothing ($file is kept)"; return; }
        tmux -L "$server" send-keys -t "$pane" -l "$cmd"
        tmux -L "$server" send-keys -t "$pane" Enter
    fi
    await "session $sid to register on $name" resumed_or_trusted "$server" "$pane" "$sid" "$pid" "$to" ||
        { refuse "resume did not register; look at the pane ($file is kept for claude-acct unpark)"; return; }
    rm -f "$file"; park_unlock
    # Its item bills this account now; left as the gateway harness it would keep a max_live slot.
    if [[ "$from" == "$GATEWAY_FROM" ]]; then
        local item
        item=$(agent-queue mine --sid "$sid" --newest 2>/dev/null)
        [[ -z "$item" ]] || agent-queue set "$item" agent=claude "account=$name" >/dev/null 2>&1 ||
            echo "claude-acct: $item still reads as on the gateway: agent-queue set failed" >&2
    fi
    got=$(resumed "$sid" "$pid" "$to")
    if [[ "$verb" == move ]]; then
        echo "claude-acct: moved $what to $name: claude ${got% *}, ${got#* }"
        record "$what" "moved from $(name_of "$from") to $name" unparked "$sid"
    else
        echo "claude-acct: unparked $what on $name ($note): claude ${got% *}, ${got#* }"
        record "$what" "unparked on $name" unparked "$sid"
    fi
}

cmd_park() { park_flow park "$@"; }

cmd_move() { park_flow move "$@"; }

# window_ledgers <session> <window> -> the window ledgers of that session whose pane is in that
# window now (by index or name; the window its ledger recorded when the pane is gone)
window_ledgers() {
    local f srv cur w
    for f in "$PARKED/$1":*; do
        [[ -f "$f" ]] || continue
        srv=$(ledger_get "$f" server)
        cur=$(tmux -L "$srv" display-message -p -t "$(ledger_get "$f" pane)" '#{window_index} #{window_name}' 2>/dev/null)
        if [[ -z "$cur" ]]; then w=$(ledger_get "$f" target); cur="${w##*:} "; fi
        [[ "${cur%% *}" == "$2" || "${cur#* }" == "$2" ]] && printf '%s\n' "$f"
    done
    return 0
}

# unpark <target>|--all -- the target names its ledger: session, session:window (the window its
# pane is in now), or a pane id, which matches the ledger that holds that pane
cmd_unpark() {
    local verb=unpark session="" what="" f rc=0 n=0 srv win pane_t
    UNPARK_EVENT=""   # only --event sets it, never the caller's environment
    case "${1:-}" in
        "") echo "claude-acct: unpark: name the tmux session, or --all" >&2; return 2 ;;
        --all)
            (($# == 1)) || { echo "claude-acct: unpark: --all takes no session" >&2; return 2; }
            drop_legacy_ledgers
            # A bulk wake, so it takes each from the shared budget (wake-pace.sh); the rest stay parked.
            # A park's why is its owner, and --all owns only why=park: fleet-dispatch resumes its
            # preempts once their run units fit (unpark_preempted) and its PR waits on the PR's merge,
            # close or red (unpark_pr_waits), and any other owner (budget: a choice to spend more) waits
            # for an unpark by name.
            local left=0 owned=() k why
            for f in "$PARKED"/*; do
                [[ -f "$f" ]] || continue
                ((n++)); k="${f##*/}"; why=$(ledger_get "$f" why)
                case "${why:-park}" in
                    park) ;;
                    preempt) owned+=("$k (preempt: fleet-dispatch resumes it)"); continue ;;
                    pr) owned+=("$k (pr $(ledger_get "$f" pr): fleet-dispatch resumes it on its merge or red)"); continue ;;
                    *) owned+=("$k ($why: claude-acct unpark $k)"); continue ;;
                esac
                # wake_take refuses every later call once it refuses one: skip the lock wait for those.
                ((WAKE_REFUSED == 0)) || { ((left++)); continue; }
                what="$k"; park_lock "$(ledger_session "$f")" || { rc=1; continue; }
                # Read before the lock: an unpark that held it may have resumed this one already.
                [[ -f "$f" ]] || { park_unlock; ((n--)); continue; }
                if wake_take unpark "$k"; then unpark_ledger unpark "$f" || rc=1; else ((left++)); fi
                park_unlock
            done
            ((n)) || echo "claude-acct: unpark: nothing is parked"
            ((${#owned[@]} == 0)) || printf 'claude-acct: unpark: left to its owner: %s\n' "${owned[@]}"
            ((left == 0)) || echo "claude-acct: unpark: $left stay parked: the wake budget is $WAKE_BUDGET per $WAKE_SETTLE_MIN min, none while fleet-assess reads HOLD; run unpark --all again then"
            return "$rc" ;;
        -*) echo "claude-acct: unpark: unknown flag '$1'" >&2; return 2 ;;
    esac
    # --event is fleet-dispatch's (unpark_pr_waits): what woke a why=pr park, which its resume prompt names.
    if [[ "${2:-}" == --event ]]; then
        case "${3:-}" in merged|closed|red) UNPARK_EVENT=$3 ;;
            *) echo "claude-acct: unpark: --event is merged, closed or red" >&2; return 2 ;; esac
        set -- "$1"
    fi
    (($# == 1)) || { echo "claude-acct: unpark: one session at a time" >&2; return 2; }
    drop_legacy_ledgers
    srv=$(split_target "$1") ||
        { echo "claude-acct: unpark: '$1' is not [server/]session[:window] or a pane id" >&2; return 2; }
    IFS=$'\037' read -r srv session win pane_t <<< "$srv"
    if [[ -n "$pane_t" ]]; then
        what="$1"
        for f in "$PARKED"/*; do
            [[ -f "$f" && "$(ledger_get "$f" pane)" == "$pane_t" ]] || continue
            [[ -z "$srv" || "$(ledger_get "$f" server)" == "$srv" ]] || continue
            ((n++)) && { refuse "more than one ledger holds that pane; name its ledger (session:%pane)"; return; }
            session="${f##*/}"
        done
        ((n)) || { refuse "not parked: no ledger holds that pane"; return; }
        win=""
    fi
    f="$PARKED/$session${win:+:$win}"
    if [[ -n "$win" && ! -f "$f" ]]; then
        # a window is named by where its pane is now, not by the index its ledger was written under
        local hits
        hits=$(window_ledgers "$session" "$win")
        (($(grep -c . <<< "$hits") > 1)) && { what="$1"; refuse "more than one ledger holds that window; unpark it by pane id"; return; }
        [[ -z "$hits" ]] || f="$hits"
    fi
    [[ -z "$srv" || ! -f "$f" || "$(ledger_get "$f" server)" == "$srv" ]] ||
        { what="$1"; refuse "parked on server $(ledger_get "$f" server), not $srv"; return; }
    [[ ! -f "$f" ]] || park_lock "$(ledger_session "$f")" || return
    unpark_ledger unpark "$f"
}
