#!/usr/bin/env bats
# agent-web-shot: which tabs --every-tab shoots, read from an app.js, which Firefox it starts, and --login's key and sign-out.
# tab_list and firefox_bin are pure, so no Firefox and no server: the app.js below is the shape assets.rs writes.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  BIN="$BATS_TEST_DIRNAME/../../.local/bin/agent-web-shot"
  APP_JS='const TAB_NAMES = ["kblab","home","flow","releases"];
const INNER_TABS = {"releases":{"tabs":[["apps","Apps"],["flow","Flow"],["flags","Flags"]]}};
const TAB_SITE = { "kblab": "kblab", "home": "work", "flow": "agents", "releases": "ops" };'
  export APP_JS
}

tabs() {
  python3 -I - "$BIN" "$@" <<'PY'
import importlib.machinery, importlib.util, os, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
site = sys.argv[2] if len(sys.argv) > 2 else None
try:
    print(" ".join(shot.tab_list(os.environ["APP_JS"], site)))
except ValueError as e:
    print(f"error: {e}")
PY
}

@test "agent-web-shot --every-tab with no site list: every tab and its inner tabs past the first" {
  run tabs
  assert_success
  assert_output "kblab home flow releases releases/flow releases/flags"
}

@test "agent-web-shot --every-tab on a site's host: only that site's tabs, so none leaves for another host" {
  run tabs ops
  assert_output "releases releases/flow releases/flags"
  run tabs work
  assert_output "home"
}

@test "agent-web-shot --every-tab on a site's host refuses an app.js with no TAB_SITE, rather than shooting every tab" {
  APP_JS=$(printf '%s\n' "$APP_JS" | grep -v TAB_SITE)
  run tabs ops
  assert_output --partial "error: the host serves site 'ops'"
  run tabs
  assert_output "kblab home flow releases releases/flow releases/flags"
}

@test "agent-web-shot --every-tab refuses an app.js with no TAB_NAMES line" {
  APP_JS='const X = 1;'
  run tabs
  assert_output --partial "error: no \`const TAB_NAMES"
}

@test "agent-web-shot --every-tab refuses a host whose site has no tab, rather than shooting nothing" {
  run tabs nope
  assert_output "error: no tab of site 'nope'"
}

@test "agent-web-shot with several --base: two ports on one host get their own PNG names" {
  run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
for base in ("http://ops.localhost:8799", "http://ops.localhost:8800"):
    print(*shot.page_name(base, "infra/runs", True), sep="|")
print(*shot.page_name("http://ops.localhost:8799", "infra/runs", False), sep="|")
PY
  assert_line --index 0 "ops.localhost:8799 #infra/runs|ops.localhost_8799_infra_runs"
  assert_line --index 1 "ops.localhost:8800 #infra/runs|ops.localhost_8800_infra_runs"
  assert_line --index 2 "#infra/runs|infra_runs"
}

# firefox_bin on a PATH of stubs: a fleet node on Debian has only firefox-esr (ar-7862).
ffbin() {
  FIREFOX_BIN="${2:-}" PATH="$1" "$(command -v python3)" -I - "$BATS_TEST_DIRNAME/../../.local/lib" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from marionette import firefox_bin
print(firefox_bin("agent-web-shot"))
PY
}

@test "agent-web-shot starts FIREFOX_BIN, else firefox, else firefox-esr, and with none says to install the fleet module (ar-7862)" {
  d="$BATS_TEST_TMPDIR/bin"; mkdir -p "$d"
  printf '#!/bin/sh\n' >"$d/firefox-esr"; chmod +x "$d/firefox-esr"
  run ffbin "$d"
  assert_success
  assert_output "$d/firefox-esr"
  cp "$d/firefox-esr" "$d/firefox"
  run ffbin "$d"
  assert_output "$d/firefox"
  run ffbin "$d" "$d/firefox-esr"
  assert_output "$d/firefox-esr"
  run ffbin "$d" "$d/gone"
  assert_failure
  assert_output --partial "FIREFOX_BIN=$d/gone is not an executable"
  rm "$d/firefox" "$d/firefox-esr"
  run ffbin "$d"
  assert_failure
  assert_output --partial "no firefox or firefox-esr on PATH: install the fleet module"
}

# A fake Marionette that records each command: the URLs a shot opens, with no Firefox.
navs() {
  python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
class Fake:
    def cmd(self, name, **p):
        if name == "WebDriver:Navigate": print("nav", p["url"])
        if name == "WebDriver:AddCookie": print("cookie", p["cookie"]["name"], p["cookie"]["value"], p["cookie"]["secure"])
        return {"value": ["releases", 12]}
shot.sign_in(Fake(), "https://site.example", "__Host-agent_web=s1d")
print(*shot.open_page(Fake(), "https://site.example", "releases/apps", "#releases/apps"))
PY
}

@test "agent-web-shot opens only agent-web's own pages, never /healthz, which the live front door serves as a download" {
  run navs
  assert_success
  assert_output "nav https://site.example/
cookie __Host-agent_web s1d True
nav about:blank
nav https://site.example/#releases/apps
12 None"
}

@test "agent-web-shot --budget names each page that missed it with its ms, so a deploy check says which tab and how long" {
  run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
for ms, drew in ((1834, None), (1000, None), (None, None), (120, "home")):
    print(shot.over_budget("agents.example #infra", ms, drew, 1000))
PY
  assert_success
  assert_output "agents.example #infra 1834 ms
None
agents.example #infra not drawn
agents.example #infra drew #home (120 ms)"
}

@test "agent-web-shot --waterfall lists the requests up to the drawn mark in start order and marks one that ended after it (ar-8498)" {
  run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
rows = [[260, 250, 510, "/api/asks/parked"], [0, 10, 10, "/"], [700, 3, 703, "/api/late"], [96, 20, 116, "/api/action"]]
print("\n".join(shot.waterfall_lines(rows, 500)))
print("\n".join(shot.waterfall_lines(rows[3:], None)))
PY
  assert_success
  assert_output "  start   wait    end  path
      0     10     10  /
     96     20    116  /api/action
    260    250    510  /api/asks/parked  (after drawn)
  start   wait    end  path
     96     20    116  /api/action"
}

@test "agent-web-shot --waterfall implies --time, so it needs no --out (ar-8498)" {
  run python3 -I "$BIN" --waterfall
  assert_failure
  assert_output --partial "name a HASH or --every-tab"
  refute_output --partial "--out is required"
}

# --login's key on the agent-web host, run here with HOME a scratch dir: no ssh, no server.
keys() {
  HOME="$BATS_TEST_TMPDIR/home" XDG_CONFIG_HOME="$BATS_TEST_TMPDIR/home/.config" python3 -I - "$BIN" "$@" <<'PY'
import importlib.machinery, importlib.util, subprocess, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
def run(script, stdin=""):
    r = subprocess.run(["sh", "-c", script], input=stdin, capture_output=True, text=True)
    if r.returncode: sys.exit(r.stderr.strip())
    return r.stdout
shot.key_session = lambda b, key, name: (print("signin", b, name), f"c-{b}")[1]
shot.post = lambda url, origin, form=None, cookie=None: print("post", url, origin, cookie)
try:
    with shot.signed_in(["https://a.example", "https://b.example"], "__Host-agent_web", run) as c:
        print("cookies", *c.values())
        if sys.argv[2:] == ["fail"]: raise RuntimeError("shot failed")
except RuntimeError as e:
    print("raised", e)
PY
}

@test "agent-web-shot --login mints a key when none exists, signs each base out, and deletes only the key it minted" {
  run keys
  assert_success
  assert_output "signin https://a.example __Host-agent_web
signin https://b.example __Host-agent_web
cookies c-https://a.example c-https://b.example
post https://a.example/logout https://a.example c-https://a.example
post https://b.example/logout https://b.example c-https://b.example"
  [ ! -e "$BATS_TEST_TMPDIR/home/.config/agent-web/login.key" ]
}

@test "agent-web-shot --login uses an existing key and never rewrites or deletes it, and signs out when a shot fails" {
  mkdir -p "$BATS_TEST_TMPDIR/home/.config/agent-web"
  k=0123456789abcdef0123456789abcdef0123456789abcdef
  printf '%s\n' "$k" >"$BATS_TEST_TMPDIR/home/.config/agent-web/login.key"
  run keys fail
  assert_success
  assert_line "post https://b.example/logout https://b.example c-https://b.example"
  assert_line "raised shot failed"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/home/.config/agent-web/login.key")" "$k"
}

@test "agent-web-shot --login refuses a key under 32 characters rather than replacing it" {
  mkdir -p "$BATS_TEST_TMPDIR/home/.config/agent-web"
  echo short >"$BATS_TEST_TMPDIR/home/.config/agent-web/login.key"
  run keys
  assert_failure
  assert_output --partial "under 32 characters"
  refute_output --partial "signin"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/home/.config/agent-web/login.key")" short
}

@test "agent-web-shot --login with no --base shoots every host of the site list agent-web keeps on its own host" {
  run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
def host(script, stdin=""):
    assert "sites.json" in script, script
    return '{"sites":[{"id":"kblab","host":"site.example"},{"id":"agents","host":"agents.site.example"}]}'
print(*shot.site_bases(host))
shot.site_bases(lambda script, stdin="": "not json")
PY
  assert_failure
  assert_line --index 0 "https://site.example https://agents.site.example"
  assert_output --partial "name each --base"
}

@test "agent-web-shot --login runs its script on the lease holder through fleet-host-run, passing stdin only when it has some" {
  stub="$BATS_TEST_TMPDIR/bin"; mkdir -p "$stub"
  printf '#!/bin/sh\necho ws\n' >"$stub/fleet-lease"
  # Records the host, the command and FLEET_SSH_STDIN, then runs the command as fleet_host_run would.
  printf '#!/bin/sh\nh=$1; shift; echo "host=$h stdin=${FLEET_SSH_STDIN:-unset} argv=$1 $2" >>"%s/calls"\nexec "$@"\n' "$BATS_TEST_TMPDIR" >"$stub/fleet-host-run"
  chmod +x "$stub"/*
  PATH="$stub:$PATH" run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
print(shot.on_agent_web_host("echo out"), end="")
print(shot.on_agent_web_host("cat", stdin="the-key\n"), end="")
shot.on_agent_web_host("echo no >&2; exit 3")
PY
  assert_failure
  assert_line --index 0 out
  assert_line --index 1 the-key
  assert_line --index 2 "agent-web-shot: --login: on ws: no"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/calls")" "host=ws stdin=unset argv=sh -c
host=ws stdin=1 argv=sh -c
host=ws stdin=unset argv=sh -c"
}
