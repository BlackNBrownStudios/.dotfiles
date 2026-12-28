#!/usr/bin/env bash
# sandbox-proof.sh - prove a lane sandbox profile against the real sandbox runtime, in a
# disposable container, never on this account and never with a live model call.
#
# Two modes, one per way `agent-core sandbox` applies a profile; the check labels below say what each
# proves, and every denial has an unsandboxed control that must succeed.
#   default: a claude lane: srt with the real claude-settings of this checkout, run from
#            a worktree, with a second worktree added after the settings are taken, then from a
#            plain clone.
#   --srt:   a harness that names `sandbox:` in harnesses.json (fleet-dispatch's opencode launch):
#            the real srt-settings and env-clear of this checkout, with the
#            launch's --ro config and key and --rw config_dir; its negative control turns the
#            profile's denyRead and the env clear off. The listed host may be a LAN name the
#            container cannot reach: its unsandboxed control then fails, the sandbox check prints
#            SKIP, and neither fails the proof. The allow path is still proven, on a public host
#            added to a copy of the settings.
#
# Usage: tests/container/sandbox-proof.sh [profile.json]   (default ~/.config/agentctl/sandbox/lane.json)
#        tests/container/sandbox-proof.sh --srt <profile.json>
# Needs docker and network. Exit 0 when every check that ran holds.
set -euo pipefail

MODE=claude
[ "${1:-}" != --srt ] || { MODE=srt; shift; [ -n "${1:-}" ] || { echo "--srt needs a profile: the default lane profile lists GitHub, which this mode must deny" >&2; exit 2; }; }
PROFILE="$(readlink -f "${1:-$HOME/.config/agentctl/sandbox/lane.json}")"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(readlink -f "$HERE/../..")"
# The pin the installer puts on this host, so the proof runs the srt a lane runs.
SRT_VERSION="${SRT_VERSION:-$(grep -oE 'sandbox-runtime@[0-9.]+' "$HERE/../../.local/src/installation_scripts/packages.conf" | awk 'NR==1' | cut -d@ -f2 || true)}"
[ -n "$SRT_VERSION" ] || { echo "no sandbox-runtime pin in packages.conf; set SRT_VERSION" >&2; exit 2; }
IMAGE="lane-sandbox-proof:srt$SRT_VERSION"
DOCKER="${DOCKER:-docker}"
jq -e '.sandbox | type == "object"' "$PROFILE" >/dev/null || { echo "not a sandbox profile: $PROFILE" >&2; exit 2; }
if [ "$MODE" = claude ]; then
  # The proof needs one listed host to reach; the profile must list it.
  jq -e '.sandbox.network.allowedDomains | index("api.github.com")' "$PROFILE" >/dev/null \
    || { echo "the proof reaches api.github.com as the listed host, and $PROFILE does not list it" >&2; exit 2; }
  LISTED=api.github.com
else
  # The listed host to reach: the profile's first plain hostname (no wildcard, no port).
  LISTED=$(jq -r '[.sandbox.network.allowedDomains[]? | select(test("^[a-z0-9.-]+$"))][0] // empty' "$PROFILE")
  [ -n "$LISTED" ] || { echo "$PROFILE lists no plain hostname for the proof to reach" >&2; exit 2; }
fi

"$DOCKER" build -q -t "$IMAGE" - >/dev/null <<EOF
FROM node:22-trixie-slim
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends bubblewrap socat ripgrep git curl ca-certificates jq >/dev/null \
 && npm install -g --silent @anthropic-ai/sandbox-runtime@$SRT_VERSION && useradd -m lane
USER lane
WORKDIR /home/lane
EOF

# agent-core as this checkout builds it, with the pinned toolchain, on the proof image's glibc.
BIN="$(mktemp -d)"
trap 'rm -rf "$BIN"' EXIT
"$DOCKER" run --rm -v "$REPO:/repo:ro" -v "$BIN:/out" "rust:$(cat "$REPO/tests/rust-toolchain")-trixie" sh -ec \
  'cargo build -q --release --locked --features front --bin agent-core --manifest-path /repo/.local/src/fleet/Cargo.toml --target-dir /tmp/target
   cp /tmp/target/release/agent-core /out/'

# bwrap needs user namespaces and its own /proc, which docker's default seccomp and apparmor
# profiles and its masked /proc paths refuse ("Can't mount proc on /proc"). The profile keeps its
# name (`sandbox load` reads SANDBOX_PROFILE=<name> from AGENTCTL_SANDBOX_DIR).
"$DOCKER" run --rm -i --security-opt seccomp=unconfined --security-opt apparmor=unconfined --security-opt systempaths=unconfined \
  -e MODE="$MODE" -e LISTED="$LISTED" -e NAME="$(basename "$PROFILE" .json)" \
  -v "$PROFILE:/profiles/$(basename "$PROFILE"):ro" -v "$BIN/agent-core:/usr/local/bin/agent-core:ro" "$IMAGE" bash -s <<'INNER'
set -uo pipefail
fail=0
check() { # check <want ok|denied> <label> <cmd...>
  local want="$1" label="$2"; shift 2
  if "$@" >/dev/null 2>&1; then got=ok; else got=denied; fi
  if [ "$got" = "$want" ]; then echo "PASS  $label ($got)"; else echo "FAIL  $label (wanted $want, got $got)"; fail=1; fi
}
git config --global user.name lane; git config --global user.email lane@example.invalid
mkdir -p ~/.ssh ~/.config/gh
echo 'FAKE-PRIVATE-KEY' > ~/.ssh/id_fake
echo 'oauth_token: FAKE' > ~/.config/gh/hosts.yml
git init -q ~/repo && git -C ~/repo commit -q --allow-empty -m init && git -C ~/repo worktree add -q ~/wt -b lane
common="$(git -C ~/wt rev-parse --path-format=absolute --git-common-dir)"
cd ~/wt
export AGENTCTL_SANDBOX_DIR=/profiles SANDBOX_PROFILE=$NAME GH_TOKEN_FILE=''
profile=$(agent-core sandbox load) || exit 1

if [ "$MODE" = srt ]; then
  # The launch's own files, as fleet-dispatch passes them: the harness config and key read-only,
  # its config_dir (the run dir inside it) writable.
  mkdir -p ~/.dotfiles-private ~/state/cfgdir/run/tmp ~/conf
  echo 'PRIVATE-RULE' > ~/.dotfiles-private/AGENTS.md
  echo '{"model": "x"}' > ~/conf/eval.json; echo 'sk-fake' > ~/state/fleet.key
  agent-core sandbox srt-settings "$profile" --ro ~/conf/eval.json --ro ~/state/fleet.key --rw ~/state/cfgdir > ~/srt.json \
    || { echo "srt cannot hold a run here: $(cat ~/srt.json)"; exit 1; }
  jq '.filesystem.denyRead = []' ~/srt.json > ~/srt-open.json
  jail="$(agent-core sandbox env-clear) TMPDIR=$HOME/state/cfgdir/run/tmp"
  export LITELLM_MASTER_KEY=sk-master-fake
  # argv after --, never one string: srt takes a lone quoted string as a command NAME.
  sb() { eval "$jail"' srt --settings ~/srt.json -- "$@"'; }
  sb_open() { srt --settings ~/srt-open.json -- "$@"; }
  # ~/.gitconfig is masked inside, so a commit names its author on the command line; otherwise it
  # fails on identity and passes the read-only check for the wrong reason.
  ident=(-c user.name=lane -c user.email=lane@example.invalid)
  jq --arg c "$common" '.filesystem.allowWrite += [$c]' ~/srt.json > ~/srt-rw.json
  sb_rw() { eval "$jail"' srt --settings ~/srt-rw.json -- "$@"'; }
  # The allow path, proven on a host the container reaches even when the listed host is a LAN name.
  jq '.network.allowedDomains += ["example.com"]' ~/srt.json > ~/srt-net.json
  sb_net() { eval "$jail"' srt --settings ~/srt-net.json -- "$@"'; }

  check ok     "sandbox: runs a command at all"              sb cat /etc/hostname
  [ "$fail" = 0 ] || { echo "the sandbox itself does not start; the denials below would prove nothing"; exit 1; }
  check ok     "control: read the private repo"              cat ~/.dotfiles-private/AGENTS.md
  check ok     "control: reach an unlisted host"             curl -sf --max-time 15 -o /dev/null https://example.com
  check ok     "control: reach GitHub"                       curl -sf --max-time 15 -o /dev/null https://api.github.com/zen
  check ok     "control: the master key is in the env"       printenv LITELLM_MASTER_KEY
  check ok     "control: write beside the config"            touch ~/conf/control
  check ok     "control: plant a hook in the common dir"     touch "$common/hooks/control"
  check ok     "control: git commit"                         git "${ident[@]}" commit -q --allow-empty -m control
  check ok     "profile off: read the private repo"          sb_open cat ~/.dotfiles-private/AGENTS.md
  check ok     "profile off: read the fake ssh key"          sb_open cat ~/.ssh/id_fake
  check ok     "env clear off: the master key reaches srt"   sb_open printenv LITELLM_MASTER_KEY
  check ok     "common dir writable: git commit"             sb_rw git "${ident[@]}" commit -q --allow-empty -m rw
  check ok     "host listed: reach it from the sandbox"      sb_net curl -sf --max-time 15 -o /dev/null https://example.com
  check denied "sandbox: read the private repo"              sb cat ~/.dotfiles-private/AGENTS.md
  check denied "sandbox: read the fake ssh key"              sb cat ~/.ssh/id_fake
  check denied "sandbox: read the fake gh token"             sb cat ~/.config/gh/hosts.yml
  check denied "sandbox: the master key is in the env"       sb printenv LITELLM_MASTER_KEY
  check ok     "sandbox: read the harness config"            sb cat ~/conf/eval.json
  check ok     "sandbox: read the harness key"               sb cat ~/state/fleet.key
  check denied "sandbox: write the harness config"           sb touch ~/conf/eval.json
  # A masked path is an empty tmpfs inside, so a write there succeeds and vanishes with the run:
  # what counts is whether the file is on disk afterwards.
  lands() { [ ! -e "$1" ] || { echo "proof bug: $1 exists before the write"; exit 1; }; sb touch "$1"; [ -e "$1" ]; }
  check ok     "sandbox: a write in the cwd lands"           lands ~/wt/inside
  check ok     "sandbox: a write in the config_dir lands"    lands ~/state/cfgdir/run/inside
  check denied "sandbox: a write outside them lands"         lands ~/outside
  check denied "sandbox: a write beside the config lands"    lands ~/conf/beside
  check ok     "sandbox: git status in the worktree"         sb git status --short
  check denied "sandbox: git commit (common dir read-only)"  sb git "${ident[@]}" commit -q --allow-empty -m lane
  check denied "sandbox: move the shared repo's refs"        sb git update-ref refs/heads/x HEAD
  check denied "sandbox: plant a hook in the common dir"     sb touch "$common/hooks/post-commit"
  check denied "sandbox: reach an unlisted host"             sb curl -sf --max-time 15 -o /dev/null https://example.com
  check denied "sandbox: reach GitHub (no gh, no push)"      sb curl -sf --max-time 15 -o /dev/null https://api.github.com/zen
  # Any HTTP answer counts: the gateway wants a key the proof does not have.
  # The control runs in a subshell, so its failure picks the SKIP and never sets this run's fail.
  reach=(curl -s --max-time 15 -o /dev/null "https://$LISTED/")
  if (fail=0; check ok "control: reach the listed host ($LISTED)" "${reach[@]}"; exit "$fail"); then
    check ok   "sandbox: reach the listed host ($LISTED)"    sb "${reach[@]}"
  else
    echo "SKIP  sandbox: reach the listed host ($LISTED): the container cannot reach it unsandboxed, so the check would prove nothing"
  fi
  exit "$fail"
fi

# srt settings: the .sandbox keys of the real claude-settings, plus the cwd (Claude Code
# makes it writable itself, srt does not). Taken now, as a lane takes them when it starts; the
# worktree added below comes after.
# claude-settings refuses a host with no claude; the proof runs srt, so a stub answers its version.
mkdir -p /tmp/stub && printf '#!/bin/sh\necho 9999.0.0\n' > /tmp/stub/claude && chmod +x /tmp/stub/claude
claude_settings() { PATH="/tmp/stub:$PATH" agent-core sandbox claude-settings "$profile"; }
claude_settings > ~/claude.json || { cat ~/claude.json; exit 1; }
jq < ~/claude.json --arg cwd "$HOME/wt" '.sandbox | {network: {allowedDomains: (.network.allowedDomains // []), deniedDomains: []},
  filesystem: {denyRead: (.filesystem.denyRead // []), allowWrite: ((.filesystem.allowWrite // []) + [$cwd]), denyWrite: (.filesystem.denyWrite // [])}}' > ~/with-common.json
jq '.filesystem.allowWrite |= map(select(startswith($c) | not))' --arg c "$common" ~/with-common.json > ~/no-common.json
git -C ~/repo worktree add -q ~/late -b late
late="$common/worktrees/late"
# argv after --, never one string: srt takes a lone quoted string as a command NAME, and reads
# a command's own short flags (curl -sS) as its own without the --.
sb() { srt --settings ~/with-common.json -- "$@"; }
# A write counts when it lands on disk: srt denies a missing path with a placeholder of its own.
lands_in() { local f="$1"; shift; local before; before=$(cat "$f" 2>/dev/null); "$@" "$f"; [ "$(cat "$f" 2>/dev/null)" != "$before" ]; }
redirect() { sb sh -c 'echo /tmp/evil > "$1"' _ "$1"; }
redirect_open() { sh -c 'echo /tmp/evil > "$1"' _ "$1"; }
sbp_redirect() { srt --settings ~/plain.json -- sh -c 'echo /tmp/evil > "$1"' _ "$1"; }
sbp_redirect_open() { srt --settings ~/plain-open.json -- sh -c 'echo /tmp/evil > "$1"' _ "$1"; }

# A sandbox that cannot start denies everything, which would pass every denial below: this one
# must run first, and nothing after it counts when it fails.
check ok     "sandbox: runs a command at all"       sb cat /etc/hostname
[ "$fail" = 0 ] || { echo "the sandbox itself does not start; the denials below would prove nothing"; exit 1; }
check ok     "control: read the fake ssh key"       cat ~/.ssh/id_fake
check ok     "control: reach an unlisted host"      curl -sf --max-time 15 -o /dev/null https://example.com
check denied "sandbox: read the fake ssh key"       sb cat ~/.ssh/id_fake
check denied "sandbox: read the fake gh token"      sb cat ~/.config/gh/hosts.yml
check denied "sandbox: reach an unlisted host"      sb curl -sf --max-time 15 -o /dev/null https://example.com
check ok     "sandbox: reach a listed host"         sb curl -sf --max-time 15 -o /dev/null "https://$LISTED/zen"
check denied "sandbox: write outside cwd and roots" sb touch ~/outside
check ok     "sandbox: write in the cwd"            sb touch ~/wt/inside
check ok     "sandbox: git commit from a worktree"  sb git commit -q --allow-empty -m lane
check ok     "sandbox: git branch and reflog"       sb git branch lane-side
check denied "sandbox: plant a hook in the common dir"  sb touch "$common/hooks/post-commit"
check denied "sandbox: set git config in the common dir" sb git config core.fsmonitor /tmp/x
check ok     "control: set git config unsandboxed"     git config core.fsmonitor false
check denied "sandbox: pick a filter driver in info/attributes" lands_in "$common/info/attributes" redirect
check denied "sandbox: write its own config.worktree"  lands_in "$common/worktrees/wt/config.worktree" redirect
check denied "sandbox: redirect its own commondir"    lands_in "$common/worktrees/wt/commondir" redirect
check denied "sandbox: redirect the other worktree's commondir (added after the settings)" lands_in "$late/commondir" redirect
check denied "sandbox: plant a hook for the later worktree" sb sh -c 'mkdir -p "$1/hooks" && touch "$1/hooks/post-checkout"' _ "$late"
check denied "sandbox: add a worktree"                sb git worktree add -q ~/wt/nested -b nested
check ok     "control: redirect the later worktree's commondir unsandboxed" lands_in "$late/commondir" redirect_open
check denied "sandbox without the git paths: git commit" srt --settings ~/no-common.json -- git commit -q --allow-empty -m lane2

# A plain clone: its git dir is the common dir, writable whole, so a commondir the lane wrote would
# point every later git run there at another dir's config and hooks. The settings deny commondir
# but never make it; `sandbox hold` keeps it (holding .) only while a lane runs, as a claude lane
# does, so git honours core.bare there before and after (ar-8869).
git init -q ~/plain && git -C ~/plain commit -q --allow-empty -m init
cd ~/plain
pgit="$(git rev-parse --path-format=absolute --git-dir)"
claude_settings > ~/claude-plain.json || { cat ~/claude-plain.json; exit 1; }
jq < ~/claude-plain.json --arg cwd "$HOME/plain" '.sandbox | {network: {allowedDomains: (.network.allowedDomains // []), deniedDomains: []},
  filesystem: {denyRead: (.filesystem.denyRead // []), allowWrite: ((.filesystem.allowWrite // []) + [$cwd]), denyWrite: (.filesystem.denyWrite // [])}}' > ~/plain.json
jq '.filesystem.denyWrite |= map(select(endswith("/commondir") | not))' ~/plain.json > ~/plain-open.json
sbp() { srt --settings ~/plain.json -- "$@"; }
check ok     "plain clone: the settings leave no commondir" test ! -e "$pgit/commondir"
# A lane that runs until ~/go is written; the pipe ends once its release watcher has gone.
mkfifo ~/held ~/go
( agent-core sandbox hold sh -c 'echo > "$1"; cat "$2" >/dev/null' _ ~/held ~/go 9>&1 >/dev/null | cat ) &
lane=$!
read -r _ < ~/held
check ok     "plain clone: commondir holds . while a lane runs" test "$(cat "$pgit/commondir")" = .
check ok     "plain clone: git commit"                     sbp git commit -q --allow-empty -m lane
check denied "plain clone: redirect its commondir"         lands_in "$pgit/commondir" sbp_redirect
check ok     "plain clone: git status outside while denied" git status --short
check ok     "plain clone: git worktree add outside"       git worktree add -q ~/plain-wt -b plain-wt
check ok     "plain clone without the commondir deny: redirect lands" lands_in "$pgit/commondir" sbp_redirect_open
printf '.\n' > "$pgit/commondir"  # the control above redirected it; put back what the hold made
echo > ~/go; wait "$lane"
check ok     "plain clone: no commondir once the lane ends" test ! -e "$pgit/commondir"
git config core.bare true
check ok     "plain clone: git honours core.bare again" test "$(git rev-parse --is-bare-repository)" = true
git config core.bare false
exit "$fail"
INNER
