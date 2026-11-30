# shellcheck shell=bash
# claude-acct lib/launch.sh: Starting a session on an account and its tokens: pick, run, scope, link, plans-store, setup-token, token, token push and token-prefix.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# first_run_done <name> <dir> -- mark Claude Code's first-run screens done for the account at <dir>
# (empty: main, ~/.claude.json), so a session nobody watches (a fleet worker on a pushed setup token)
# opens on its prompt, not the theme picker. Sets hasCompletedOnboarding and touches no other key:
# never a token, oauthAccount or folder trust. A file that is not JSON is left alone.
first_run_done() {
    local f="$HOME/.claude.json" tmp
    if [[ -n "$2" ]]; then [[ -d "$2" ]] || return 0; f="$2/.claude.json"; fi
    # Write through a symlinked config, never over the link; an empty file is a config not made yet.
    f=$(readlink -f "$f") || return 0
    [[ -s "$f" ]] || { printf '{"hasCompletedOnboarding": true}\n' > "$f"; return 0; }
    jq -e '.hasCompletedOnboarding == true' "$f" >/dev/null 2>&1 && return 0
    tmp=$(mktemp "$f.XXXXXX") || return 0
    if jq '.hasCompletedOnboarding = true' "$f" > "$tmp" 2>/dev/null; then
        mv "$tmp" "$f"
    else
        rm -f "$tmp"
        echo "claude-acct: $1: $f is not JSON, first-run left as is" >&2
    fi
}

cmd_link() {
    local name dir e src dst bk
    plans_store   # first, so the accounts below share the linked store
    while IFS=$'\037' read -r name dir; do
        first_run_done "$name" "$dir"
        [[ -n "$dir" && -d "$dir" ]] || continue
        for e in "${SHARED[@]}"; do
            # One hop to the real file: Claude Code follows a single symlink and renames a
            # temp file over its target, so linking to a stow link would replace that link.
            [[ -e "$MAIN_DIR/$e" ]] || continue
            src="$(readlink -f "$MAIN_DIR/$e")" dst="$dir/$e"
            if [[ -L "$dst" && "$(readlink -f "$dst")" == "$src" ]]; then
                # Already shares main's entry; repoint a two-hop link at the real file.
                [[ "$(readlink "$dst")" == "$src" ]] || ln -sfn "$src" "$dst"
                continue
            fi
            if [[ -d "$dst" && ! -L "$dst" && " ${MERGE[*]} " == *" $e "* ]]; then
                find "$dst" -mindepth 1 -maxdepth 1 -exec mv -n -t "$src" {} +
                rmdir "$dst" 2>/dev/null   # anything left (a name clash) is parked below
            fi
            if [[ -e "$dst" || -L "$dst" ]]; then
                # Never delete what an account already had: park it for a manual merge.
                bk="$dir/.pre-share-$(date +%F)"
                mkdir -p "$bk"
                [[ -e "$bk/$e" ]] && bk="$bk/$$" && mkdir -p "$bk"
                mv "$dst" "$bk/$e"
                echo "claude-acct: $name: moved existing $e to $bk/" >&2
            fi
            ln -s "$src" "$dst"
        done
    done < <(accounts)
}

# plans_store [--init]: Claude Code writes plans to ~/.claude/plans; the one store is
# ~/.agent/plans/_live, which store-sync versions and carries to peers, and ~/.claude/plans is a
# link to it. A project's entry in ~/.agent/plans/<project>/ is a relative link ../_live/<name>
# (85-sync-plans.sh), so it resolves in every clone. A machine links only once _live exists,
# which on a peer means git brought it; the first machine passes --init. Two machines each
# creating _live would collide on every plan name in the merge.
plans_store() {
    local root="$HOME/.agent/plans" live main="$MAIN_DIR/plans" e f n parked
    local -a ents
    live="$root/_live"
    if [[ "$(readlink "$main" 2>/dev/null)" != "$live" ]]; then
        if [[ ! -d "$live" ]]; then
            [[ "${1:-}" == --init ]] || return 0
            if [[ -d "$main" && ! -L "$main" ]]; then mkdir -p "$root" && mv "$main" "$live" || return 1
            else mkdir -p "$live" || return 1; fi
        fi
        # Still here: a peer's own plans dir, or the old link to ~/.agent/plans (setup_ai_memory
        # made it), whose top-level plans were the store. Each joins _live: a name _live lacks,
        # or a newer copy.
        if [[ -L "$main" && -d "$main" ]]; then ents=("$main"/*.md)
        elif [[ -d "$main" ]]; then ents=("$main"/* "$main"/.[!.]*); fi
        for e in ${ents[@]+"${ents[@]}"}; do   # the + form: bash 3.2 (mac) calls an empty array unset
            [[ -e "$e" || -L "$e" ]] || continue
            n=${e##*/}
            [[ -e "$live/$n" && ! "$e" -nt "$live/$n" ]] || cp -pR "$e" "$live/" || return 1
        done
        if [[ -d "$main" && ! -L "$main" ]]; then
            parked="$main.pre-live-$(date +%F)"
            [[ -e "$parked" ]] && parked="$parked.$$"
            mv "$main" "$parked" || return 1
            echo "claude-acct: merged $main into $live, the old dir is $parked" >&2
        fi
        [[ -e "$main" && ! -L "$main" ]] && { echo "claude-acct: $main is not a dir, left as is" >&2; return 1; }
        mkdir -p "${main%/*}" && ln -sfn "$live" "$main" || return 1
    fi
    # A project's own copy of a _live plan becomes the link; a newer copy is the one kept, the
    # older text stays in ~/.agent git. The reserved project keys (_unscoped, _runner) are
    # projects too; only the store and the archive are skipped (ar-3294: 25 _unscoped twins).
    while IFS= read -r f; do
        n=${f##*/}
        [[ -f "$live/$n" && ! -L "$live/$n" ]] || continue
        [[ "$f" -nt "$live/$n" ]] && { cp -p "$f" "$live/$n" || continue; }
        ln -sfn "../_live/$n" "$f"
    done < <(find "$root" -maxdepth 2 \( -path "$live" -o -path "$root/_archive" \) -prune -o -path "$root/*/*" -type f -name '*.md' -print 2>/dev/null)
}

cmd_pick() {
    cmd_link
    local b name dir note
    if [[ -n "${1:-}" ]]; then
        while IFS=$'\037' read -r name dir; do
            [[ "$name" == "$1" ]] && { printf '%s\n' "$dir"; return 0; }
        done < <(accounts)
        echo "claude-acct: no account '$1' in $CONF (have: $(accounts | cut -d$'\037' -f1 | paste -sd' '))" >&2
        return 1
    fi
    b=$(best)
    if [[ -z "$b" ]]; then
        echo "claude-acct: no usage data, using the default account" >&2
        return 0
    fi
    IFS=$'\037' read -r _ name dir note <<< "$b"
    echo "claude-acct: $name ($note)" >&2
    # Told, never refused: a human start goes ahead whatever the pace, and never moves to the
    # paid Lazer reserve on its own; the hint names it, `cl --lazer` is the human's choice. The
    # one automatic path onto Lazer is a dispatch run pass routing an item there (fleet-dispatch start_item).
    local rows
    rows=$(usage_json nospend | jq -s .)
    local picked
    picked=$(jq -c --arg n "$name" '.[] | select(.name == $n)' <<< "$rows")
    if [[ -n "$picked" && "$(jq -r .room.ok <<< "$picked")" == false ]]; then
        echo "claude-acct: $name would be refused an automatic start, $(jq -r .room.why <<< "$picked"); this start goes ahead" >&2
    fi
    if jq -e 'length > 0 and all(.[]; .room.capped)' <<< "$rows" >/dev/null; then
        echo "claude-acct: every account is spent; cl --lazer runs Sonnet on the Lazer reserve, where dispatch passes already route Sonnet-lane items" >&2
    fi
    printf '%s\n' "$dir"
}

# acct_name <name|dir> -> the account's name ('' when it is none); empty arg and "-" are main
acct_name() {
    local want="${1:-}" name dir
    [[ "$want" == "-" ]] && want=""
    want=$(norm_dir "${want/#\~/$HOME}")
    while IFS=$'\037' read -r name dir; do
        [[ "$name" == "${1:-}" ]] && { printf '%s' "$name"; return 0; }
        [[ "$(norm_dir "$dir")" == "$want" ]] && { printf '%s' "$name"; return 0; }
    done < <(accounts)
    return 1
}

# acct_token <name> -> the token on stdout; exit 1 and nothing when the account has none. Silent
# for "never set up"; one line on stderr when rbw is locked (it would prompt, which an unattended
# start cannot answer); the session then starts with no token, and the line names the fix.
acct_token() {
    local t
    if ! command -v rbw >/dev/null 2>&1 || ! rbw unlocked >/dev/null 2>&1; then
        t=$(cat "$TOKEN_DIR/$1" 2>/dev/null) || t=''
        if [[ "$t" == sk-ant-oat* ]]; then printf '%s' "$t"; return 0; fi
        command -v rbw >/dev/null 2>&1 &&
            echo "claude-acct: rbw is locked and this machine has no pushed copy, so $1 starts with no setup token: rbw unlock, or claude-acct token push here" >&2
        return 1
    fi
    t=$(rbw get "$TOKEN_ENTRY$1" 2>/dev/null) || return 1
    [[ "$t" == sk-ant-oat* ]] || return 1
    printf '%s' "$t"
}

# token [name|dir]
cmd_token() {
    local name
    name=$(acct_name "${1:-}") || { echo "claude-acct token: no account '${1:-}' in $CONF" >&2; return 1; }
    acct_token "$name"
}

# push_shell <host> <cmd>: run cmd (stdin passed through) on host: here for localhost or this
# machine's own name, else over ssh with no prompt
push_shell() {
    case "$1" in
        localhost|127.0.0.1|"$(hostname -s 2>/dev/null)"|"$(hostname 2>/dev/null)") bash -c "$2" ;;
        *) ssh -T -o BatchMode=yes -o ConnectTimeout=10 "$1" "$2" ;;
    esac
}

# token push <host...>: copy every account's token from this machine's unlocked rbw to each host's
# TOKEN_DIR (0600), over ssh stdin: never an argument, never a pane. Then ask the host's own
# claude-acct for each, so a host whose dotfiles predate the copy reads as failed. Exit 1 when any
# host failed, 2 when rbw cannot be read here.
cmd_token_push() {
    (($#)) || { echo "usage: claude-acct token push <host...>" >&2; return 2; }
    command -v rbw >/dev/null 2>&1 && rbw unlocked >/dev/null 2>&1 ||
        { echo "claude-acct token push: rbw is locked or missing here; rbw unlock, then re-run" >&2; return 2; }
    local host n dir t sum fail=0 ok
    # the host's TOKEN_DIR, expanded there; on its own line so the headless-launch scan reads no `claude -p`
    local rdir='${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/tokens'
    local -a have=()
    while IFS=$'\037' read -r n dir; do
        if [[ "$(rbw get "$TOKEN_ENTRY$n" 2>/dev/null)" == sk-ant-oat* ]]; then have+=("$n")
        else echo "claude-acct token push: $n has no token in rbw: claude-acct setup-token $n" >&2; fail=1; fi
    done < <(accounts)
    for host in "$@"; do
        [[ "$host" == -* ]] && { echo "claude-acct token push: '$host' is not a host" >&2; fail=1; continue; }
        ok=()
        for n in "${have[@]}"; do
            t=$(rbw get "$TOKEN_ENTRY$n" 2>/dev/null) || t=''
            sum=$(printf '%s' "$t" | cksum)
            # one ssh: write the copy from stdin, compare its bytes with ours, then check that the
            # host's claude-acct is new enough to read a copy. This machine (localhost or its own
            # name) runs the same command here: ssh to itself needs a host key nobody accepted.
            if printf '%s' "$t" | push_shell "$host" \
                "umask 077 && d=$rdir && mkdir -p \"\$d\" && cat > \"\$d/.$n.tmp\" && mv -f \"\$d/.$n.tmp\" \"\$d/$n\" && [ \"\$(cksum < \"\$d/$n\")\" = '$sum' ] && PATH=\$HOME/.local/bin:\$PATH claude-acct token $n >/dev/null 2>&1"; then
                ok+=("$n")
            else
                echo "claude-acct token push: $host: $n failed (ssh, a short write, or its claude-acct does not read the copy: pull its dotfiles)" >&2
                fail=1
            fi
        done
        t=''
        echo "$host: ${ok[*]:-none} read back"
    done
    return "$fail"
}

# token-prefix [dir] -> `CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token <dir>)" ` when that account has a
# token now (from rbw, or the pushed copy where rbw is locked), else nothing: an account without one
# starts signed out (acct_token says why on stderr; check tokens trips on it). The pane's shell
# reads the token again at launch.
cmd_token_prefix() {
    local name
    name=$(acct_name "${1:-}") || return 0
    acct_token "$name" >/dev/null 2>&1 || return 0
    printf 'CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token %q)" ' "${1:--}"
}

# check_tokens: exit 1 when a token is expired, inside TOKEN_WARN_DAYS or missing, 2 when rbw cannot be read.
# The reader of the `expires:` notes is token-expiry (every rbw entry that carries one); this adds the
# one Claude fact it cannot know, that every account in the accounts file must hold a token: it is the
# account's only sign-in, so a session on it stops on "Not logged in". The claude-acct-tokens Sentinel
# watch runs this hourly. A locked rbw says `unreadable:`, which the watch reads as UNKNOWN (ERROR past
# its hold), not a token trip: the 2026-11-24 reboot locked it and the watch paged a token fault with
# every token good (ar-3611).
check_tokens() {
    local name dir
    local -a req=()
    while IFS=$'\037' read -r name dir; do req+=(--require "$TOKEN_ENTRY$name"); done < <(accounts)
    "$ACCT_BIN/token-expiry" "${req[@]}"
}

# setup_one <name> <dir> <renew> -> mint, verify and store one account's token. Exit 0 stored or
# already held, 1 failed (the reason printed). The token lives in a shell variable and in the 0600
# files of one mktemp -d, removed on return or by the trap if the run is interrupted; it is never an argument and never printed here.
setup_one() {
    local name="$1" dir="$2" renew="$3" email tok='' tmp pty ent ed other code exp note
    email=$(email_of "$dir")
    echo "== $name: sign in as ${email:-the account you use for $name (its email is unknown here)} =="
    if [[ "$renew" != 1 ]] && acct_token "$name" >/dev/null 2>&1; then
        echo "   $name already has a token (rbw $TOKEN_ENTRY$name); --renew replaces it"; return 0
    fi
    tmp=$(mktemp -d) || return 1
    SETUP_TMP="$tmp"   # removed by cmd_setup_token's trap if the run is interrupted
    chmod 700 "$tmp"
    pty="$tmp/pty.log"
    echo "   claude setup-token opens a browser: sign in as ${email:-that account}, approve, and the token prints."
    # claude runs on a scratch config dir: minting a token must not touch the account's login state.
    if command -v script >/dev/null 2>&1; then
        # claude draws at the terminal's own width, so a token it wraps is cut short in the capture:
        # only a whole one (TOKEN_LEN) is taken, else the hidden paste below asks for it.
        script -qf -c "env CLAUDE_CONFIG_DIR=$(printf %q "$tmp/cfg") claude setup-token" "$pty" || true
        tok=$(sed 's/\x1b\[[0-9;?]*[a-zA-Z]//g' "$pty" 2>/dev/null | tr -d '\r' |
            grep -oE 'sk-ant-oat[0-9]*-[A-Za-z0-9_-]+' | awk -v n="$TOKEN_LEN" 'length($0) == n { t = $0 } END { print t }')
    else
        CLAUDE_CONFIG_DIR="$tmp/cfg" claude setup-token || true
    fi
    if [[ -z "$tok" ]]; then
        printf '   token not read from the screen; paste it (hidden): '
        read -rs tok || true; echo
    fi
    if [[ "$tok" != sk-ant-oat* ]]; then
        echo "   $name: no token (it starts sk-ant-oat); nothing stored" >&2; rm -rf "$tmp"; return 1
    fi
    # Verify: one tiny call that must bill the subscription, so no API key may be in play.
    if [[ -n "${ANTHROPIC_API_KEY:-}${ANTHROPIC_AUTH_TOKEN:-}" ]]; then
        echo "   $name: ANTHROPIC_API_KEY or ANTHROPIC_AUTH_TOKEN is set, so the call would not bill the subscription; unset it and re-run" >&2
        rm -rf "$tmp"; return 1
    fi
    if ! env -u ANTHROPIC_BASE_URL CLAUDE_CONFIG_DIR="$tmp/cfg" CLAUDE_CODE_OAUTH_TOKEN="$tok" \
            claude -p 'Reply with the word ok' --model haiku --max-turns 1 >"$tmp/probe.out" 2>&1 || ! grep -qiw ok "$tmp/probe.out"; then
        echo "   $name: the token did not run a call; nothing stored" >&2; rm -rf "$tmp"; return 1
    fi
    echo "   verified: one haiku call ran on the token"
    # The header goes in on stdin (-K -): argv is readable by every process on the machine.
    code=$(printf 'header = "Authorization: Bearer %s"\n' "$tok" |
        curl -sS -m 10 -K - -o /dev/null -w '%{http_code}' "$USAGE_URL" -H "anthropic-beta: oauth-2025-04-20" 2>/dev/null) || code=000
    if [[ "$code" == 200 ]]; then note=accepted; else note="rejected (HTTP $code)"; fi
    echo "   usage endpoint: $note"
    exp=$(date -d '+365 days' +%F)
    note=$(printf 'email: %s\nminted: %s\nexpires: %s\nusage_endpoint: %s' "${email:-unknown}" "$(date +%F)" "$exp" "$note")
    # rbw add/edit open $EDITOR on a temp file; ours copies the entry in, so the token is never an argument.
    ent="$tmp/entry"; ed="$tmp/editor"
    printf '%s\n\n%s\n' "$tok" "$note" > "$ent"
    printf '#!/bin/sh\ncat %q > "$1"\n' "$ent" > "$ed"; chmod 700 "$ed"
    if rbw get "$TOKEN_ENTRY$name" >/dev/null 2>&1; then
        EDITOR="$ed" VISUAL="$ed" rbw edit "$TOKEN_ENTRY$name" || { echo "   $name: rbw edit failed" >&2; rm -rf "$tmp"; return 1; }
    else
        EDITOR="$ed" VISUAL="$ed" rbw add "$TOKEN_ENTRY$name" || { echo "   $name: rbw add failed" >&2; rm -rf "$tmp"; return 1; }
    fi
    if [[ "$(rbw get "$TOKEN_ENTRY$name" 2>/dev/null)" != "$tok" ]]; then
        echo "   $name: rbw does not hold the token it was given; check the vault entry $TOKEN_ENTRY$name" >&2
        rm -rf "$tmp"; return 1
    fi
    rm -rf "$tmp"
    echo "   stored: rbw $TOKEN_ENTRY$name, expires $exp"
}

# setup-token [--renew] [name]
cmd_setup_token() {
    local renew=0 want="" name dir n row fail=0
    while (( $# )); do
        case "$1" in
            --renew) renew=1 ;;
            -*) echo "usage: claude-acct setup-token [--renew] [name]" >&2; return 2 ;;
            *) want="$1" ;;
        esac
        shift
    done
    # The pty transcript and the entry file hold the token while a run lasts; an interrupt removes them.
    trap 'rm -rf "${SETUP_TMP:-}"; exit 130' INT TERM
    trap 'rm -rf "${SETUP_TMP:-}"' EXIT
    command -v rbw >/dev/null 2>&1 || { echo "claude-acct setup-token: rbw is not installed" >&2; return 1; }
    rbw unlocked >/dev/null 2>&1 || { echo "claude-acct setup-token: rbw is locked; run rbw unlock first" >&2; return 1; }
    command -v claude >/dev/null 2>&1 || { echo "claude-acct setup-token: claude is not on PATH" >&2; return 1; }
    if [[ -n "$want" ]]; then
        name=$(acct_name "$want") || { echo "claude-acct setup-token: no account '$want' in $CONF" >&2; return 1; }
    fi
    # Rows are read first: a loop fed from accounts would hand setup_one's paste prompt that file as stdin.
    local -a rows
    mapfile -t rows < <(accounts)
    for row in "${rows[@]}"; do
        IFS=$'\037' read -r n dir <<< "$row"
        [[ -z "$want" || "$n" == "$name" ]] || continue
        setup_one "$n" "$dir" "$renew" || fail=1
    done
    return "$fail"
}

# cmd_run [--acct <name>] [claude args]: exec claude on the account cmd_pick chooses. Main is the
# unset dir, so an alt account inherited from a parent session is dropped, not passed on. The
# project label is added per launch, as claude-telemetry.sh asks. Unattended runs pick through
# agentctl-run instead; runner_contract.bats fails on a claude started any other way.
cmd_run() {
    local dir
    if [[ "${1:-}" == --acct ]]; then
        dir=$(cmd_pick "${2:?claude-acct run: --acct needs an account name}") || return 1
        shift 2
    else
        dir=$(cmd_pick)
    fi
    if [[ -n "$dir" ]]; then export CLAUDE_CONFIG_DIR="$dir"; else unset CLAUDE_CONFIG_DIR; fi
    # The account's own token, or none: one inherited from a parent session is another account's.
    unset CLAUDE_CODE_OAUTH_TOKEN
    local tok
    if tok=$(cmd_token "${dir:--}") && [[ -n "$tok" ]]; then export CLAUDE_CODE_OAUTH_TOKEN="$tok"; fi
    tok=''
    # An account session's harness is claude, which the Stop hook records when none is set: a
    # gateway parent's AGENT_HARNESS (claude-lazer) must not label it.
    unset AGENT_HARNESS
    set +u
    # shellcheck source=/dev/null
    . "$HOME/.config/shared-hooks/claude-telemetry.sh" 2>/dev/null
    set -u
    if declare -F claude_telemetry_launch >/dev/null; then
        OTEL_RESOURCE_ATTRIBUTES="$(claude_telemetry_launch)"; export OTEL_RESOURCE_ATTRIBUTES
    fi
    cmd_scope claude "$@"
}

# cmd_scope <command...>: move this process into its own systemd user scope, named
# agent-<project>-<item>-<pid>.scope (each part systemd-escaped, so a literal '-' only separates them;
# the item is empty for a hand start), then exec the command, so its pid (a dispatch pane's pid) stays
# the same. node-inventory-metrics (home-config) reports each scope's CPU and memory with its project
# and queue item, and agent-host-budget's agent-.scope drop-in holds it to the agent CPUs. In a tmux
# pane the description reads as tmux's own, "tmux child pane <pid> ... launched by process <server
# pid>", so `wt orphans` ends what the session left once the pane closes (worktree.sh
# wt_closed_pane_scopes reads both pids by word position: keep the shape).
# A hand start outside tmux is the human's own terminal session: it stays in that terminal's scope,
# which agent-hold never lowers and the agent CPU cap never holds. With no user manager (macOS, a
# shell with no XDG_RUNTIME_DIR), or when the manager refuses the scope, the command runs unscoped,
# and on Linux says so.
cmd_scope() {
    [[ $# -gt 0 ]] || { echo "claude-acct scope: name a command" >&2; return 2; }
    [[ "$(uname -s)" == Linux ]] || exec "$@"
    local p i u d spid pane pp
    i=${AGENT_QUEUE_ITEM:-}
    if [[ -n "${TMUX:-}" ]]; then
        # TMUX is "<socket>,<server pid>,<session>"; the pane's pid is the ancestor the server started.
        spid=${TMUX#*,}; spid=${spid%%,*}; pane=$$
        while pp=$(awk '/^PPid:/ { print $2 }' "/proc/$pane/status" 2>/dev/null) && [[ -n "$pp" && "$pp" != "$spid" && "$pp" -gt 1 ]]; do
            pane=$pp
        done
    fi
    [[ -n "$i" || "${pp:-}" == "${spid:-x}" ]] || exec "$@"
    if ! command -v busctl >/dev/null || [[ ! -S "${XDG_RUNTIME_DIR:-/nonexistent}/systemd/private" ]]; then
        echo "claude-acct scope: no systemd user manager here, so this session runs in no agent scope" >&2
        exec "$@"
    fi
    # shellcheck disable=SC2016
    p=$(bash -c '. "$1" && resolve_project_name "$2"' _ "${PROJECT_NAME_LIB:-$HOME/.config/shared-hooks/project-name.sh}" "$PWD" 2>/dev/null)
    u="agent-$(systemd-escape -- "$p")-$(systemd-escape -- "$i")-$$.scope"
    d="agent session for ${p:-no project}${i:+ item $i}"
    [[ "${pp:-}" != "${spid:-x}" ]] || d="tmux child pane $pane runs $d launched by process $spid"
    # systemd-run --scope would exec the command itself, and a scope it fails to start (a name a
    # leftover scope still holds, a manager that refuses it) would then start no session at all.
    busctl --user call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager \
        StartTransientUnit 'ssa(sv)a(sa(sv))' "$u" fail 3 PIDs au 1 "$$" Description s "$d" \
        CollectMode s inactive-or-failed 0 >/dev/null ||
        echo "claude-acct scope: the user manager did not start $u, so this session runs in no agent scope" >&2
    exec "$@"
}
