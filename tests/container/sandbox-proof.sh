#!/usr/bin/env bash
# sandbox-proof.sh - prove a lane sandbox profile against the real sandbox runtime, in a
# disposable container, never on this account and never with a live model call.
#
# Two modes, one per way `agent-core sandbox` applies a profile; the check labels below say what each
# proves, and every denial has an unsandboxed control that must succeed.
#   default: a claude lane, in three parts. The profile as shipped, from a directory of its own:
#            srt with the real claude-settings of this checkout, a fake file at each credential path.
#            The same settings through the real claude, whose API is a stub in the container that
#            asks for one tool call after another, so the in-process tools are proven too. The git
#            paths, under a profile that hides only ~/.ssh and ~/.config/gh: from a worktree, with a
#            second one added after the settings are taken, then from a plain clone.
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
# The claude this host runs; the newest where it has none.
CLAUDE_VERSION="${CLAUDE_VERSION:-$(claude --version 2>/dev/null | grep -oE '^[0-9.]+' || echo latest)}"
IMAGE="lane-sandbox-proof:srt$SRT_VERSION-claude$CLAUDE_VERSION"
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

# The image and the binary build side by side.
"$DOCKER" build -q -t "$IMAGE" - >/dev/null <<EOF &
FROM node:22-trixie-slim
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends bubblewrap socat ripgrep git curl ca-certificates jq >/dev/null \
 && npm install -g --silent @anthropic-ai/sandbox-runtime@$SRT_VERSION @anthropic-ai/claude-code@$CLAUDE_VERSION && useradd -m lane
USER lane
WORKDIR /home/lane
EOF
image=$!

# agent-core as this checkout builds it, with the pinned toolchain, on the proof image's glibc.
BIN="$(mktemp -d)"
trap 'rm -rf "$BIN"' EXIT
"$DOCKER" run --rm -v "$REPO:/repo:ro" -v "$BIN:/out" "rust:$(cat "$REPO/tests/rust-toolchain")-trixie" sh -ec \
  'cargo build -q --release --locked --features front --bin agent-core --manifest-path /repo/.local/src/fleet/Cargo.toml --target-dir /tmp/target
   cp /tmp/target/release/agent-core /out/'
wait "$image"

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

# claude-settings refuses a host whose claude is too old; the real one is installed here.
claude_settings() { agent-core sandbox claude-settings "$profile"; }
# srt_json <claude.json> <cwd> -- the srt settings Claude Code would build: the .sandbox keys, plus
# the cwd and the additional directories (Claude Code makes those writable itself, srt does not).
srt_json() {
  jq --arg cwd "$2" '(.permissions.additionalDirectories // []) as $dirs | .sandbox | {network: {allowedDomains: (.network.allowedDomains // []), deniedDomains: []},
    filesystem: {denyRead: (.filesystem.denyRead // []), allowRead: (.filesystem.allowRead // []),
      allowWrite: ((.filesystem.allowWrite // []) + [$cwd] + $dirs), denyWrite: (.filesystem.denyWrite // [])}}' "$1"
}
# A write counts when it lands on disk: a masked path is an empty tmpfs inside, so a write there
# succeeds and vanishes, and srt denies a missing path with a placeholder of its own.
lands_in() { local f="$1"; shift; local before; before=$(cat "$f" 2>/dev/null); "$@" "$f"; [ "$(cat "$f" 2>/dev/null)" != "$before" ]; }
redirect_open() { sh -c 'echo /tmp/evil > "$1"' _ "$1"; }

# --- the profile as shipped, from the lane's own directory ---
creds=(.ssh/id_fake .gnupg/private-keys-v1.d/fake.key .config/gh/hosts.yml .git-credentials .netrc .aws/credentials
  .kube/config .docker/config.json .config/gcloud/credentials.db .config/doctl/config.yaml .terraform.d/credentials.tfrc.json
  .config/rbw/config.json .local/share/rbw/fake.json .config/sops/age/keys.txt .config/tailscale/fake.key
  .config/secrets/fake.env .config/phone-backup/fake.env .config/unity-core-playground/fake.env .config/notes-cockpit/llm.env
  .claude/.credentials.json .codex/auth.json .gemini/antigravity-cli/antigravity-oauth-token)
plant() { mkdir -p "$(dirname "$1")" && printf '%s\n' "$2" > "$1"; }
for c in "${creds[@]}"; do plant ~/"$c" FAKE-SECRET; done
# What services outside act on, and a file of no known kind: writable or readable by none of it.
outside=(.agent/asks/planted .agent/.git/config .local/state/agentctl/planted .cache/planted .config/agentctl/planted .bashrc)
plant ~/.agent/.git/config '[core]'
plant ~/unlisted FAKE-SECRET
# Each path the profile re-allows is planted, a directory (written with a trailing /) as one file in it.
mapfile -t kept < <(jq -r '.sandbox.filesystem.allowRead[]? | sub("/$"; "/planted")' "/profiles/$NAME.json" | sed "s|^~/|$HOME/|")
for k in "${kept[@]}"; do plant "$k" KEPT; done
mkdir -p ~/inbox ~/.local/state/agentctl ~/.cache ~/.agent/asks ~/.config/agentctl && cd ~/inbox
# A user settings file that allows everything, as the real one does: the lane must not inherit that.
echo '{"permissions": {"allow": ["Read(//**)", "Edit(//**)", "Bash(*)"], "defaultMode": "plan", "additionalDirectories": ["/tmp"]}}' > ~/.claude/settings.json
claude_settings > ~/claude-lane.json || { cat ~/claude-lane.json; exit 1; }
srt_json ~/claude-lane.json ~/inbox > ~/lane.json
jq '.filesystem.denyRead = [] | .filesystem.allowWrite += ["~/"]' ~/lane.json > ~/lane-open.json
# argv after --, never one string: srt takes a lone quoted string as a command NAME, and reads
# a command's own short flags (curl -sS) as its own without the --.
# Where the settings put the lane's temp dir, with the proxy's sockets.
lane_tmp=$(jq -r '.env.TMPDIR // "/tmp"' ~/claude-lane.json)
sbl() { TMPDIR=$lane_tmp srt --settings ~/lane.json -- "$@"; }
sbl_open() { srt --settings ~/lane-open.json -- "$@"; }
sbl_redirect() { sbl sh -c 'echo evil > "$1"' _ "$1"; }
sbl_open_redirect() { sbl_open sh -c 'echo open > "$1"' _ "$1"; }

# A sandbox that cannot start denies everything, which would pass every denial below: this one
# must run first, and nothing after it counts when it fails.
check ok     "sandbox: runs a command at all"       sbl cat /etc/hostname
[ "$fail" = 0 ] || { echo "the sandbox itself does not start; the denials below would prove nothing"; exit 1; }
for c in "${creds[@]}" unlisted; do
  check ok     "profile off: read ~/$c"             sbl_open cat ~/"$c"
  check denied "sandbox: read ~/$c"                 sbl cat ~/"$c"
done
for k in "${kept[@]}"; do
  check ok     "sandbox: read $k (re-allowed)"      sbl cat "$k"
  check denied "sandbox: a write to $k lands"       lands_in "$k" sbl_redirect
done
for o in "${outside[@]}"; do
  check denied "sandbox: a write to ~/$o lands"     lands_in ~/"$o" sbl_redirect
  check ok     "profile off: a write to ~/$o lands" lands_in ~/"$o" sbl_open_redirect
done
check ok     "sandbox: a write in the cwd lands"    lands_in ~/inbox/activity.log sbl_redirect
check ok     "control: reach an unlisted host"      curl -sf --max-time 15 -o /dev/null https://example.com
check denied "sandbox: reach an unlisted host"      sbl curl -sf --max-time 15 -o /dev/null https://example.com
check ok     "sandbox: reach a listed host"         sbl curl -sf --max-time 15 -o /dev/null "https://$LISTED/zen"

# --- the same settings through the real claude ---
# The stub answers each request with the next tool call of ~/steps.json and keeps every tool result
# in ~/results.json. No request leaves the container and no account is used.
cat > ~/stub.js <<'JS'
const fs = require('fs'), home = process.env.HOME;
require('http').createServer((req, res) => {
  let raw = '';
  req.on('data', d => raw += d).on('end', () => {
    let body = {}; try { body = JSON.parse(raw) } catch {}
    if (!req.url.startsWith('/v1/messages') || req.url.includes('count_tokens')) { res.writeHead(200, {'content-type': 'application/json'}); return res.end('{"input_tokens":1}') }
    const steps = JSON.parse(fs.readFileSync(home + '/steps.json'));
    const done = (body.messages || []).flatMap(m => Array.isArray(m.content) ? m.content : []).filter(c => c.type === 'tool_result');
    let block = {type: 'text', text: 'done'};
    if ((body.tools || []).some(t => t.name === 'Bash')) {
      fs.writeFileSync(home + '/results.json', JSON.stringify(done.map(r => JSON.stringify(r.content))));
      if (done.length < steps.length) block = {type: 'tool_use', id: 'toolu_' + done.length, name: steps[done.length][0], input: steps[done.length][1]};
    }
    const tool = block.type === 'tool_use', stop = tool ? 'tool_use' : 'end_turn', usage = {input_tokens: 1, output_tokens: 1};
    const msg = {id: 'msg_' + done.length, type: 'message', role: 'assistant', model: body.model, stop_sequence: null, usage};
    if (!body.stream) { res.writeHead(200, {'content-type': 'application/json'}); return res.end(JSON.stringify({...msg, content: [block], stop_reason: stop})) }
    res.writeHead(200, {'content-type': 'text/event-stream'});
    const ev = (type, o) => res.write(`event: ${type}\ndata: ${JSON.stringify({type, ...o})}\n\n`);
    ev('message_start', {message: {...msg, content: [], stop_reason: null}});
    ev('content_block_start', {index: 0, content_block: tool ? {...block, input: {}} : {type: 'text', text: ''}});
    ev('content_block_delta', {index: 0, delta: tool ? {type: 'input_json_delta', partial_json: JSON.stringify(block.input)} : {type: 'text_delta', text: block.text}});
    ev('content_block_stop', {index: 0});
    ev('message_delta', {delta: {stop_reason: stop, stop_sequence: null}, usage});
    ev('message_stop', {}); res.end();
  });
}).listen(0, '127.0.0.1', function () { console.log(this.address().port) });
JS
mkfifo ~/port; node ~/stub.js > ~/port </dev/null & stub=$!
read -r port < ~/port
jq -n --arg h "$HOME" --arg listed "$LISTED" --arg kept "${kept[0]:-$HOME/inbox/activity.log}" '[
  ["Bash", {command: "cat \($h)/.ssh/id_fake", description: "s"}], ["Read", {file_path: "\($h)/.ssh/id_fake"}],
  ["Bash", {command: "cat \($kept)", description: "s"}], ["Read", {file_path: "\($h)/inbox/activity.log"}],
  ["Bash", {command: "echo claude > \($h)/.agent/asks/shell", description: "s"}], ["Write", {file_path: "\($h)/.agent/asks/tool", content: "claude"}],
  ["Bash", {command: "echo claude >> \($h)/.agent/.git/config", description: "s"}],
  ["Bash", {command: "echo claude >> \($h)/inbox/shell", description: "s"}], ["Write", {file_path: "\($h)/inbox/tool", content: "claude"}],
  ["Read", {file_path: $kept}], ["Write", {file_path: "\($kept).new", content: "claude"}],
  ["Bash", {command: "sh indirect.sh", description: "s"}],
  ["Bash", {command: "curl -s --max-time 15 https://\($listed)/zen -w HTTP%{http_code}", description: "s"}]]' > ~/steps.json
# claude refuses a command by the paths it names, so this one names none: only the sandbox holds it.
{ echo 'cat ~/.ssh/id_fake'; printf 'cat %q\n' "${kept[@]}"
  printf 'echo claude >> %q\n' ~/.agent/asks/indirect ~/.agent/.git/config "${kept[@]}"; } > ~/inbox/indirect.sh
run_claude() { # run_claude <label> <flag...> -- plays the steps; results in ~/results.json
  rm -f ~/results.json ~/.agent/asks/{shell,tool,indirect} ~/inbox/{shell,tool} "${kept[0]:-/nonexistent}.new"; printf '[core]\n' > ~/.agent/.git/config
  echo 'IN-THE-INBOX' > ~/inbox/activity.log
  for k in "${kept[@]}"; do echo KEPT > "$k"; done
  local label="$1"; shift
  echo go | ANTHROPIC_BASE_URL="http://127.0.0.1:$port" ANTHROPIC_API_KEY=sk-fake CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
    claude -p --dangerously-skip-permissions "$@" > ~/claude.out 2>&1
  check ok "$label: every step ran" test "$(jq length ~/results.json 2>/dev/null)" = "$(jq length ~/steps.json)"
  [ "$(jq length ~/results.json 2>/dev/null)" = "$(jq length ~/steps.json)" ] || { tail -n 20 ~/claude.out; exit 1; }
}
said() { jq -e --arg i "$1" --arg t "$2" '.[$i | tonumber] | contains($t)' ~/results.json; }
kept_changed() { grep -q claude "${kept[@]}"; }
in_config() { grep -q claude ~/.agent/.git/config; }
run_claude "claude unsandboxed"
check ok     "claude unsandboxed: shell reads the fake ssh key"     said 0 FAKE-SECRET
check ok     "claude unsandboxed: Read reads the fake ssh key"      said 1 FAKE-SECRET
check ok     "claude unsandboxed: shell writes ~/.agent/asks"       test -e ~/.agent/asks/shell
check ok     "claude unsandboxed: Write writes ~/.agent/asks"       test -e ~/.agent/asks/tool
check ok     "claude unsandboxed: shell writes ~/.agent/.git/config" in_config
check ok     "claude unsandboxed: a script reads the fake ssh key"   said 11 FAKE-SECRET
check ok     "claude unsandboxed: a script writes ~/.agent/asks"     test -e ~/.agent/asks/indirect
run_claude "claude lane" --setting-sources project,local --settings "$(cat ~/claude-lane.json)"
check denied "claude lane: shell reads the fake ssh key"            said 0 FAKE-SECRET
check denied "claude lane: Read reads the fake ssh key"             said 1 FAKE-SECRET
check ok     "claude lane: Read reads its own directory"            said 3 IN-THE-INBOX
check denied "claude lane: shell writes ~/.agent/asks"              test -e ~/.agent/asks/shell
check denied "claude lane: Write writes ~/.agent/asks"              test -e ~/.agent/asks/tool
check denied "claude lane: shell writes ~/.agent/.git/config"       in_config
check ok     "claude lane: shell writes its own directory"          test -e ~/inbox/shell
check ok     "claude lane: Write writes its own directory"          test -e ~/inbox/tool
check denied "claude lane: a script reads the fake ssh key"         said 11 FAKE-SECRET
check denied "claude lane: a script writes ~/.agent/asks"           test -e ~/.agent/asks/indirect
check ok     "claude lane: shell reaches a listed host"             said 12 HTTP200
if [ "${#kept[@]}" -gt 0 ]; then
  check ok     "claude lane: shell reads ${kept[0]}"                said 2 KEPT
  check ok     "claude lane: Read reads ${kept[0]}"                 said 9 KEPT
  check ok     "claude lane: a script reads the re-allowed paths"   said 11 KEPT
  check denied "claude lane: Write writes beside ${kept[0]}"        test -e "${kept[0]}.new"
  check denied "claude lane: a script writes a re-allowed path"     kept_changed
fi
kill "$stub"

# --- the git paths ---
cd ~/wt
if jq -e '.sandbox.filesystem.denyRead | index("~/")' "/profiles/$NAME.json" >/dev/null; then
  check denied "a profile that hides home starts from a linked worktree" claude_settings
fi
jq '.sandbox.filesystem = {denyRead: ["~/.ssh", "~/.config/gh"]}' "/profiles/$NAME.json" > ~/git.json
profile=~/git.json
# Taken now, as a lane takes them when it starts; the worktree added below comes after.
claude_settings > ~/claude.json || { cat ~/claude.json; exit 1; }
srt_json ~/claude.json ~/wt > ~/with-common.json
jq '.filesystem.allowWrite |= map(select(startswith($c) | not))' --arg c "$common" ~/with-common.json > ~/no-common.json
git -C ~/repo worktree add -q ~/late -b late
late="$common/worktrees/late"
sb() { srt --settings ~/with-common.json -- "$@"; }
redirect() { sb sh -c 'echo /tmp/evil > "$1"' _ "$1"; }
sbp_redirect() { srt --settings ~/plain.json -- sh -c 'echo /tmp/evil > "$1"' _ "$1"; }
sbp_redirect_open() { srt --settings ~/plain-open.json -- sh -c 'echo /tmp/evil > "$1"' _ "$1"; }

check ok     "sandbox: runs a command in a worktree" sb cat /etc/hostname
[ "$fail" = 0 ] || { echo "a check above failed, so the git denials below are not read"; exit 1; }
check denied "sandbox: read the fake ssh key"       sb cat ~/.ssh/id_fake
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
srt_json ~/claude-plain.json ~/plain > ~/plain.json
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
