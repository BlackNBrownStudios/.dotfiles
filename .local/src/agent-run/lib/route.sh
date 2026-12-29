# shellcheck shell=bash
# This file is SOURCED, never executed (SC2148).
#
# route.sh -- WHOSE wire, WHOSE money, WHOSE data.
#
# The orthogonal half of role.sh. A ROLE says what an agent may DO; a ROUTE says
# where its tokens GO. Two registries composed at invocation, never a matrix: 4
# roles x 6 routes is 10 files, not 24, and a <role>-<route> file is a bug.
#
# WHY IT HAD TO EXIST BEFORE THE SCRUB COULD LAND. scrub.sh removes every
# transport variable unconditionally, which is correct -- an inherited
# ANTHROPIC_BASE_URL is an accident that looks like a configuration. But
# a runner can legitimately NEED the gateway, and without a route it could only
# say so by exporting ANTHROPIC_BASE_URL and letting agentctl-run inherit it. To the
# receiving process, "declared in my .conf" and "left over in this shell" are the
# same bytes. That indistinguishability IS the bug; a route file is what makes a
# declaration legible as one. So the scrub is only safe once there is a way to
# say the thing out loud.
#
# Search path, first hit wins:
#   $AGENTCTL_ROUTES/<n>.route            test override, single dir
#   ~/.config/agentctl/routes/<n>.route   PRIVATE overlay: site-specific, names hosts
#   <agent-run>/routes/<n>.route          PUBLIC: ships with the code
#
# Note the public tier lives in the SOURCE tree, not ~/.config/agentctl -- that
# whole directory is gitignored in the public repo, so the plan's "public .route
# files" could not have been executed as written. A machine with no private
# overlay therefore resolves `subscription` and REFUSES `client` by name, rather
# than silently doing something.

# shellcheck source=../../../lib/exit-codes.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/exit-codes.sh"   # EX_CONFIG, EX_TEMPFAIL

route_die() { printf 'agentctl-run: %s\n' "$*" >&2; exit "$EX_CONFIG"; }

route_dirs() {
  [ -n "${AGENTCTL_ROUTES:-}" ] && { printf '%s\n' "$AGENTCTL_ROUTES"; return 0; }
  printf '%s\n' "$HOME/.config/agentctl/routes"
  printf '%s\n' "${SELF_DIR:-}/routes"
}

route_list() {
  local d
  while IFS= read -r d; do
    [ -d "$d" ] || continue
    ls -1 "$d"/*.route 2>/dev/null | sed 's|.*/||; s|\.route$||'
  done < <(route_dirs) | sort -u
}

# Reads the whole list before the loop: returning mid-read closed the pipe while route_dirs was
# still writing, and its printf failed with a broken pipe on stderr (CI, 2026-11-07).
route_file() {
  local name="$1" d dirs
  mapfile -t dirs < <(route_dirs)
  for d in "${dirs[@]}"; do
    [ -r "$d/$name.route" ] && { printf '%s' "$d/$name.route"; return 0; }
  done
  return 1
}

# route_load <name> -- source and validate. Fails closed on every uncertainty.
#
# Required keys start at the __unset__ sentinel so that "the author forgot
# ROUTE_PERSONAL_SAFE" and "ROUTE_PERSONAL_SAFE=no" can never be the same
# observable. role.sh uses the same trick for the same reason.
# route_native -> 0 when the transport is a vendor's own endpoint on the CLI's own login (claude, codex, agy): no
# router in the path, so no failover edge exists.
route_native() { case "$ROUTE_TRANSPORT" in anthropic-native|openai-native|google-native) return 0 ;; esac; return 1; }

route_load() {
  local name="$1" f
  f="$(route_file "$name")" || route_die "unknown route '$name'.
Available: $(route_list | tr '\n' ' ')"

  ROUTE_DESC=__unset__ ROUTE_TRANSPORT=__unset__ ROUTE_PAYER=__unset__
  ROUTE_PERSONAL_SAFE=__unset__ ROUTE_WORK_SAFE=__unset__ ROUTE_FALLBACK_SAFE=__unset__
  ROUTE_BASE_URL="" ROUTE_MODEL_CLAUDE="" ROUTE_MODEL_RAW="" ROUTE_MODEL_OPENCODE=""
  ROUTE_KEY_SOURCE="none" ROUTE_HARNESSES="" ROUTE_NOTE=""
  ROUTE_VERIFY_MODEL="" ROUTE_VERIFY_API_BASE=""

  # shellcheck source=/dev/null
  . "$f"
  ROUTE_NAME="$name" ROUTE_FILE="$f"

  local k
  for k in ROUTE_DESC ROUTE_TRANSPORT ROUTE_PAYER ROUTE_PERSONAL_SAFE ROUTE_WORK_SAFE ROUTE_FALLBACK_SAFE; do
    [ "${!k}" = __unset__ ] && route_die "route '$name' ($f) does not set $k.
Every key is explicit here on purpose: a forgotten one must not read as a 'no'."
  done

  case "$ROUTE_TRANSPORT" in
    anthropic-native|openai-native|google-native|anthropic-gateway|openai-compatible) ;;
    *) route_die "route '$name': ROUTE_TRANSPORT='$ROUTE_TRANSPORT' is not one of anthropic-native|openai-native|google-native|anthropic-gateway|openai-compatible" ;;
  esac

  # I1. A gateway route claiming personal-safety while sitting behind a failover
  # edge is a silent paid-route spill expressed as a config error. Fallbacks fire INSIDE
  # the router, AFTER the key check, so a scoped key cannot stop the spill.
  if [ "$ROUTE_PERSONAL_SAFE" = yes ] && ! route_native \
     && [ "$ROUTE_FALLBACK_SAFE" != yes ]; then
    route_die "route '$name' claims PERSONAL_SAFE=yes on a non-native transport while
FALLBACK_SAFE=no. A failover edge fires inside the router, after the key check,
so that combination cannot be honoured. Refusing to load it."
  fi

  # I2. Claude Code canonicalizes model ids and silently DROPS one it cannot
  # parse, so a parenthesised gateway id in this field is a trap that presents as
  # "the pin did nothing". Make it untypeable instead.
  if [ -n "$ROUTE_MODEL_CLAUDE" ] && ! grep -qE '^[a-z0-9][a-z0-9-]*$' <<<"$ROUTE_MODEL_CLAUDE"; then
    route_die "route '$name': ROUTE_MODEL_CLAUDE='$ROUTE_MODEL_CLAUDE' is not a bare
canonical id. Claude Code drops what it cannot parse, so this pin would silently
do nothing. Use ROUTE_MODEL_RAW for ids with spaces or parentheses."
  fi

  # I3. An unfalsifiable safety claim is not a safety claim: if a route asserts
  # FALLBACK_SAFE it must name what `llm-probe admit` should probe.
  if [ "$ROUTE_FALLBACK_SAFE" = yes ] && ! route_native \
     && { [ -z "$ROUTE_VERIFY_MODEL" ] || [ -z "$ROUTE_VERIFY_API_BASE" ]; }; then
    route_die "route '$name' claims FALLBACK_SAFE=yes but names no ROUTE_VERIFY_MODEL /
ROUTE_VERIFY_API_BASE, so nothing can ever check it."
  fi

  # I4. Catches a copy-paste of the client route with the safety flag left on.
  if [ "$ROUTE_PERSONAL_SAFE" = yes ] && [ "$ROUTE_PAYER" = client ]; then
    route_die "route '$name': PERSONAL_SAFE=yes with PAYER=client is a contradiction."
  fi

  # I5. A native route with a base URL is a gateway route lying about itself.
  if route_native && [ -n "$ROUTE_BASE_URL" ]; then
    route_die "route '$name': $ROUTE_TRANSPORT must not set ROUTE_BASE_URL."
  fi
}

# route_resolve -- the name, in precedence order. DEFAULTING rather than failing
# on absence is what makes migration a provable no-op: a runner that names no
# route keeps the behaviour it had.
route_resolve() {
  local def=subscription
  case "${harness:-}" in codex) def=chatgpt ;; agy) def=antigravity ;; esac   # each native harness defaults to its own login
  printf '%s' "${AGENTCTL_ROUTE:-${ROUTE:-${ROLE_ROUTE:-$def}}}"
}

# route_data_class -- what KIND of data this invocation handles.
# Defaults to `personal`, deliberately the strictest: that is true of dream,
# nightly-sync, comms, sessions and ask-resume, and it forces a work runner to
# declare `work` explicitly rather than inheriting a permissive default.
route_data_class() {
  printf '%s' "${AGENTCTL_DATA_CLASS:-${DATA_CLASS:-personal}}"
}

# route_check_pair -- the interlock. Runs BEFORE the harness file is sourced, so
# "the harness was never invoked" is structurally true rather than incidental.
route_check_pair() {
  local dc; dc="$(route_data_class)"
  case "$dc" in
    personal)
      [ "$ROUTE_PERSONAL_SAFE" = yes ] || route_die "REFUSED: DATA_CLASS=personal on route '$ROUTE_NAME'
(PERSONAL_SAFE=$ROUTE_PERSONAL_SAFE, payer=$ROUTE_PAYER). Personal data does not go there.
Set DATA_CLASS explicitly if this work is genuinely not personal." ;;
    work)
      [ "$ROUTE_WORK_SAFE" = yes ] || route_die "REFUSED: DATA_CLASS=work on route '$ROUTE_NAME'
(WORK_SAFE=$ROUTE_WORK_SAFE)." ;;
    public) : ;;
    *) route_die "REFUSED: unknown DATA_CLASS='$dc'. An unrecognised label is not permissive." ;;
  esac
  if [ -n "$ROUTE_HARNESSES" ] && [ -n "${harness:-}" ]; then
    case " $ROUTE_HARNESSES " in
      *" $harness "*) : ;;
      *) route_die "REFUSED: route '$ROUTE_NAME' does not support harness '$harness'
(ROUTE_HARNESSES='$ROUTE_HARNESSES'). This is a declared incompatibility, not a guess." ;;
    esac
  fi
}

# route_key -- resolve the credential, or empty for an unauthenticated origin.
route_key() {
  local src
  for src in ${ROUTE_KEY_SOURCE//,/ }; do
    case "$src" in
      none)  printf ''; return 0 ;;
      oauth) printf ''; return 0 ;;   # the CLI's own stored credentials
      file:*)
        local f="${src#file:}"; f="${f/#\~/$HOME}"
        [ -r "$f" ] || continue
        # A key file the world can read is not a key. Refuse rather than warn:
        # a soft failure here degrades to "spend the personal subscription instead".
        local mode; mode="$(stat -c '%a' "$f" 2>/dev/null)"
        case "$mode" in
          *00|*0) : ;;
          *) route_die "route '$ROUTE_NAME': key file $f is mode $mode; run: chmod 600 $f" ;;
        esac
        tr -d '\r\n' < "$f"; return 0 ;;
      rbw:*)
        command -v rbw >/dev/null 2>&1 || continue
        local v; v="$(timeout 5 rbw get "${src#rbw:}" 2>/dev/null || true)"
        [ -n "$v" ] && { printf '%s' "$v"; return 0; } ;;
      env:*) printf '%s' "${!src#env:}" ; return 0 ;;
    esac
  done
  printf ''
}

# route_apply -- export the transport. Runs AFTER the scrub, which is the point:
# the environment the harness sees is built from a declaration, not inherited.
# NOTE ON STYLE: every branch below uses `if`, never `[ -n "$x" ] && export ...`.
# Under `set -e` a trailing && chain that evaluates FALSE makes the function
# return non-zero and kills the caller -- which is exactly what happened the
# first time this ran, and it presented as the whole command producing no output
# and no error at all. An empty model pin is a normal state, not a failure.
# route_account -- the subscription account a native oauth run spends from. The caller's
# choice wins (AGENTCTL_ACCOUNT: an account name, a config dir, or "default" for main; shepherd
# and dispatch pass the one `claude-acct room` named), else `claude-acct pick`, the choice `cl`
# makes. An inherited CLAUDE_CONFIG_DIR never decides: unset means main, and "main" cannot be
# told apart from "nobody chose", which is how every timer runner sat on a spent main account.
# `pick`, not `room`: a runner is a small call, and room refuses whenever all accounts are over
# pace. Without claude-acct the run refuses rather than falling back to main.
route_account() {
  local cmd="${AGENTCTL_ACCT_CMD:-claude-acct}" want="${AGENTCTL_ACCOUNT:-}" dir tok
  ROUTE_ACCOUNT_FROM='claude-acct pick'
  if [ -n "$want" ]; then ROUTE_ACCOUNT_FROM='$AGENTCTL_ACCOUNT'; fi
  if [ "$want" = default ]; then
    dir=''
  elif [ "${want:0:1}" = / ]; then
    dir="$want"
  else
    command -v "$cmd" >/dev/null 2>&1 ||
      role_die "no $cmd on PATH: a subscription run must pick its account. Install it or set AGENTCTL_ACCOUNT."
    # The name, when one was given, goes through pick, which knows the account list.
    dir="$("$cmd" pick ${want:+"$want"} 2>/dev/null)" ||
      role_die "$cmd pick ${want} failed: no account to run on."
  fi
  ROUTE_ACCOUNT="${dir:-default}"
  if [ -n "$dir" ]; then export CLAUDE_CONFIG_DIR="$dir"; else unset CLAUDE_CONFIG_DIR; fi
  # The account's long-lived token (claude-acct setup-token), when it has one: the scrub took any
  # inherited token, so the only one a run carries is the one for the account it chose.
  unset CLAUDE_CODE_OAUTH_TOKEN
  if command -v "$cmd" >/dev/null 2>&1; then
    tok="$("$cmd" token "${dir:--}" 2>/dev/null)" || tok=''
    if [ "${tok:0:10}" = sk-ant-oat ]; then export CLAUDE_CODE_OAUTH_TOKEN="$tok"; fi
    tok=''
  fi
  return 0
}

# route_source_room <default source> -- the claude-acct source a native plan run spends from: SOURCE
# when the caller names one (the agent conf: codex-core for priority-must work), else the default (codex, agy)
# (dispatch sessions); their reserves are in ~/.config/claude-acct/sources. A headless call has no
# other gate: a plan bills no dollars, so dollar caps never bind it. It refuses only on what holds the
# source itself (capped, its reserve, its 5h window, its parent pool); pace, live sessions and
# max_live are dispatch's to weigh, not a single small call's. An unread source is let through,
# because `check pace` already reports it and a night of work should not stop on a read error.
route_source_room() {
  local cmd="${AGENTCTL_ACCT_CMD:-claude-acct}" src="${SOURCE:-$1}" row rc=0 held
  command -v "$cmd" >/dev/null 2>&1 ||
    role_die "no $cmd on PATH: a plan run must check its source ($src)."
  row="$("$cmd" room --source "$src" --json 2>/dev/null)" || rc=$?
  case "$rc" in
    0|2) ;;
    1) held="$(jq -r '[.room.reasons[] | select(IN("capped", "reserve", "five_hour", "parent"))] | join(",")' <<<"$row" 2>/dev/null)" ||
         role_die "$cmd room --source $src printed no row."
       [ -z "$held" ] || role_die "source $src has no room ($held): $(jq -r .room.why <<<"$row")" ;;
    *) role_die "no claude-acct source '$src' (SOURCE=${SOURCE:-}): name a row of ~/.config/claude-acct/sources." ;;
  esac
  ROUTE_SOURCE="$src"
  if [ "$rc" = 2 ]; then ROUTE_SOURCE="$src (unread, let through)"; fi
  return 0
}

route_apply() {
  local key; key="$(route_key)"
  case "$ROUTE_TRANSPORT" in
    anthropic-native)
      if [ -n "$ROUTE_MODEL_CLAUDE" ]; then export ANTHROPIC_MODEL="$ROUTE_MODEL_CLAUDE"; fi
      if [ "$ROUTE_KEY_SOURCE" = oauth ]; then route_account; fi
      ;;
    anthropic-gateway)
      export ANTHROPIC_BASE_URL="$ROUTE_BASE_URL"
      if [ -n "$ROUTE_MODEL_CLAUDE" ]; then export ANTHROPIC_MODEL="$ROUTE_MODEL_CLAUDE"; fi
      # Bearer, not API key: the gateway authenticates with ANTHROPIC_AUTH_TOKEN,
      # and setting both makes Claude Code prefer the wrong one.
      if [ -n "$key" ]; then export ANTHROPIC_AUTH_TOKEN="$key"; fi
      unset ANTHROPIC_API_KEY
      ;;
    openai-native)      # the Codex CLI's own ChatGPT login; the scrub already took any API key
      if [ "$ROUTE_KEY_SOURCE" = oauth ]; then route_source_room codex; fi
      ;;
    google-native)      # agy's own Google (AI Pro) login; the scrub already took any Gemini or Vertex key
      if [ "$ROUTE_KEY_SOURCE" = oauth ]; then route_source_room agy; fi
      ;;
    openai-compatible)
      export LLM_BASE_URL="$ROUTE_BASE_URL"
      if [ -n "$ROUTE_MODEL_RAW" ]; then export LLM_MODEL="$ROUTE_MODEL_RAW"; fi
      if [ -n "$key" ]; then export LLM_API_KEY="$key"; fi
      ;;
  esac
  return 0
}

# route_provenance -- WHERE the route name came from. Printed rather than just
# the value, because "which route" and "who chose it" are different questions and
# the second is the one you ask when a runner is on the wrong wire.
route_provenance() {
  if   [ -n "${ROUTE_FROM:-}" ];   then printf '%s' "$ROUTE_FROM"
  elif [ -n "${ROLE_ROUTE:-}" ];   then printf -- 'role default'
  else                                  printf -- 'built-in default'
  fi
}

route_explain() {
  printf 'route:       %s  (from: %s)\n' "$ROUTE_NAME" "$(route_provenance)"
  printf 'route file:  %s\n' "$ROUTE_FILE"
  printf 'transport:   %s%s\n' "$ROUTE_TRANSPORT" "${ROUTE_BASE_URL:+ -> $ROUTE_BASE_URL}"
  printf 'payer:       %s\n' "$ROUTE_PAYER"
  if [ -n "${ROUTE_ACCOUNT:-}" ]; then
    printf 'account:     %s  (from: %s)\n' "$ROUTE_ACCOUNT" "$ROUTE_ACCOUNT_FROM"
  fi
  if [ -n "${ROUTE_SOURCE:-}" ]; then printf 'source:      %s\n' "$ROUTE_SOURCE"; fi
  printf 'safety:      personal=%s work=%s fallback=%s\n' \
    "$ROUTE_PERSONAL_SAFE" "$ROUTE_WORK_SAFE" "$ROUTE_FALLBACK_SAFE"
  printf 'data class:  %s  -> ALLOW\n' "$(route_data_class)"
  # A fingerprint proves WHICH key without revealing it.
  local k; k="$(route_key)"
  if [ -n "$k" ]; then
    printf 'key:         %s (present, sha256:%s)\n' "$ROUTE_KEY_SOURCE" \
      "$(printf '%s' "$k" | sha256sum | cut -c1-12)"
  else
    printf 'key:         %s (none sent)\n' "$ROUTE_KEY_SOURCE"
  fi
  if [ -n "$ROUTE_NOTE" ]; then printf 'note:        %s\n' "$ROUTE_NOTE"; fi
  return 0
}
# Rust or bash: Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | carried by: stays | system: dispatch
