#!/usr/bin/env bats
# agent-web-shot: which tabs --every-tab shoots, read from an app.js, which Firefox it starts, --login's key and sign-out, and its site-list check.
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

@test "agent-web-shot --login refuses a --base off agent-web's site list before it posts, naming the site hosts (ar-9818)" {
  stub="$BATS_TEST_TMPDIR/bin"; mkdir -p "$stub" "$BATS_TEST_TMPDIR/home/.config/agent-web"
  printf '{"sites":[{"id":"kblab","host":"kblab.example"},{"id":"agents","host":"agents.kblab.example"}]}' >"$BATS_TEST_TMPDIR/home/.config/agent-web/sites.json"
  printf '#!/bin/sh\necho ws\n' >"$stub/fleet-lease"
  # Records each script it runs on the "host", then runs it here.
  printf '#!/bin/sh\nshift; printf "%%s\\n---\\n" "$3" >>"%s/calls"\nexec "$@"\n' "$BATS_TEST_TMPDIR" >"$stub/fleet-host-run"
  chmod +x "$stub"/*
  PATH="$stub:$PATH" HOME="$BATS_TEST_TMPDIR/home" XDG_CONFIG_HOME="$BATS_TEST_TMPDIR/home/.config" \
    run python3 -I "$BIN" --login --base http://127.0.0.1:8790 --out "$BATS_TEST_TMPDIR/out" settings
  assert_failure
  assert_output "agent-web-shot: --login: http://127.0.0.1:8790 is not on agent-web's site list, whose Host gate answers it 404; use a site host as --base: https://kblab.example, https://agents.kblab.example"
  # Only the site list was read: no key taken, so nothing was posted.
  run grep -c -- --- "$BATS_TEST_TMPDIR/calls"
  assert_output 1
  run grep -q login.key "$BATS_TEST_TMPDIR/calls"
  assert_failure
  [ ! -e "$BATS_TEST_TMPDIR/home/.config/agent-web/login.key" ]
  # A site host passes whatever its case, port or trailing dot.
  run python3 -I - "$BIN" <<'PY'
import importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
shot.on_site_list(["https://Agents.kblab.example:443", "https://kblab.example."], ["https://kblab.example", "https://agents.kblab.example"])
print("passed")
# With no list to check against, a named --base goes on with a warning rather than blocking every --login run.
print(shot.site_bases(lambda script, stdin="": "", need=False))
PY
  assert_success
  # stdout is buffered behind stderr here, so the lines are matched in any order.
  assert_line passed
  assert_line "agent-web-shot: --login could not read agent-web's site list (agent-web's host has no sites.json copy), so the --base hosts go unchecked"
  assert_line None
}

@test "agent-web-shot --login names the Host gate when /login/key answers its 404 \"not found\", and a missing key otherwise (ar-9818)" {
  run python3 -I - "$BIN" <<'PY'
import email.message, importlib.machinery, importlib.util, sys
loader = importlib.machinery.SourceFileLoader("agent_web_shot", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
shot = importlib.util.module_from_spec(spec); loader.exec_module(shot)
for body in ["not found", "<!doctype html><p>Key sign-in is not set up.</p>"]:
    shot.post = lambda url, origin, form=None, cookie=None: (404, email.message.Message(), body)
    try:
        shot.key_session("http://10.0.0.5:8790", "k" * 48, "__Host-agent_web")
    except SystemExit as e:
        print(e)
PY
  assert_success
  assert_line --index 0 'agent-web-shot: --login: http://10.0.0.5:8790/login/key answered agent-web'"'"'s Host gate 404 "not found": its host is not on the site list; use a site host as --base, or no --base for every one'
  assert_line --index 1 "agent-web-shot: --login: http://10.0.0.5:8790/login/key answered 404 with no session cookie (a 403 or 404 mid-run: another --login run may have deleted the key it minted)"
}

# --walk (../../.local/lib/agent_web_walk.py) with a fake queue and notes (every command it runs is
# printed as `run: <argv>`) and a fake page: WALK_PAGE is a JSON map of control to the page's answer,
# WALK_CALLER the caller kind, WALK_TMUX_NAME the tmux session name a session caller reads, WALK_ROW the row the add files ("" for none), WALK_AUDIT the audit lines,
# WALK_ADD_SIGNAL=1 a SIGTERM landing as the add returns, WALK_LIST_FAIL=1 every list after the first failing.
# Its host_run fakes agent-web's host: the claude start prints `host: start` and gives WALK_CLAUDE (refused
# with WALK_CLAUDE_FAIL), the undo prints `host: undo` (refused with WALK_UNDO_FAIL=1), any other script
# reads the audit; `claude:` says at the end whether the walk's claude is still up.
walk() {
  python3 -I - "$BATS_TEST_DIRNAME/../../.local/lib" <<'PY'
import json, os, sys, time
sys.path.insert(0, sys.argv[1])
import agent_web_walk as w
active, lists, claude = {}, [], []
def run(argv):
    print("run: " + " ".join(argv))
    if argv[:3] == ["env", "-u", "CLAUDE_CODE_SESSION_ID"]:
        argv = argv[3:]
    if argv[:2] == ["agent-panel", "caller"]:
        return 0, json.dumps({"kind": os.environ.get("WALK_CALLER", "human")}), ""
    if argv[:2] == ["tmux", "display-message"]:
        return 0, os.environ.get("WALK_TMUX_NAME", "") + "\n", ""
    if argv[:2] == ["agent-queue", "add"]:
        slug = argv[argv.index("--slug") + 1]
        active[slug] = {"slug": slug, "state": "running" if "--running" in argv else "queued",
                        "row": os.environ.get("WALK_ROW", "agent-runtime:ar-1")}
        if os.environ.get("WALK_ADD_SIGNAL") == "1":
            w._exit_on_signal(15, None)
        return 0, "", ""
    if argv[:2] == ["agent-queue", "list"]:
        lists.append(1)
        if os.environ.get("WALK_LIST_FAIL") == "1" and len(lists) > 1:
            return 1, "", "store-sync lock held"
        return 0, "".join(json.dumps(i) + "\n" for i in active.values()), ""
    if argv[:2] == ["agent-queue", "move"]:
        if os.environ.get("WALK_MOVE_FAIL") == "1":
            return 1, "", "the queue lock is held"
        active[argv[2]]["state"] = argv[3]
        return 0, "", ""
    if argv[:2] == ["agent-queue", "drop"]:
        active.pop(argv[2], None)
        return 0, "", ""
    return 0, "", ""
page = json.loads(os.environ.get("WALK_PAGE", "{}"))
class Page:
    def __init__(self, m, rec, ready, shoot):
        self.rec = rec
    def open_item(self):
        return os.environ.get("WALK_SEEN", "1") == "1"
    def session(self, c, verb):
        r = page.get(verb, {"ok": ""})
        if r == "signal":
            w._exit_on_signal(15, None)
        if r == "raise":
            raise RuntimeError("the browser went away")
        return r, f"/out/walk-{verb}.png"
    def __getattr__(self, name):
        control = name.replace("_", "-")
        def drive():
            r = page.get(control, {"ok": ""})
            if r == "raise":
                raise RuntimeError("the browser went away")
            if control == "return-why" and "ok" in r:
                active.pop(self.rec.slug, None)  # agent-web's return closed the item
            return r, f"/out/walk-{control}.png"
        return drive
w.Walk = Page
now = int(time.time())
audit = os.environ.get("WALK_AUDIT", "").replace("NOW", str(now))
def host_run(script):
    if "new-session" in script:
        print("host: start")
        claude.append(1)
        if os.environ.get("WALK_CLAUDE_FAIL"):
            raise SystemExit("fleet-host-run razer-laptop: exit 1: " + os.environ["WALK_CLAUDE_FAIL"])
        return os.environ.get("WALK_CLAUDE", "%9 1 sid-1") + "\n"
    if "kill-session" in script:
        print("host: undo")
        if os.environ.get("WALK_UNDO_FAIL") == "1":
            raise SystemExit("fleet-host-run razer-laptop: exit 1: left: ledger")
        claude.clear()
        return ""
    return audit
try:
    code = w.run_walk(None, "https://agents.example", None, lambda n: f"/out/walk-{n}.png", host_run, slug="aw-walk-t", run=run)
except SystemExit as e:
    code = f"exit: {e}"
except RuntimeError as e:
    code = f"raised: {e}"
print(f"code: {code}")
print("left: " + " ".join(active))
print("claude: " + ("up" if claude else "gone"))
PY
}

ALL_AUDITED='{"at":NOW,"action":"session.parked","target":"aw-walk/aw-walk-t:1","outcome":"ok"}
{"at":NOW,"action":"session.unparked","target":"aw-walk-t:%9","outcome":"ok","via":"cli"}
{"at":NOW,"action":"item.returned","target":"aw-walk-t","outcome":"ok"}
{"at":NOW,"action":"item.bumped","target":"aw-walk-t","outcome":"ok","to":"normal"}
{"at":NOW,"action":"board.tagged","target":"- [ ] x <!-- id:ar-1 -->","outcome":"ok"}'

@test "agent-web-shot --walk prints one line per control with its screenshot, in the order it drove them, and removes its item and row" {
  WALK_AUDIT=$ALL_AUDITED run walk
  assert_success
  assert_line --index 0 --partial "run: agent-panel caller --json"
  assert_line --partial "run: env -u CLAUDE_CODE_SESSION_ID agent-queue add --project agent-runtime --priority low --tags at:2099-01-01T00:00 --slug aw-walk-t"
  # park and unpark run before the item controls, on the walk's own claude, removed right after
  assert_line --index 3 "host: start"
  assert_line --index 4 "$(printf 'ok park\t/out/walk-park.png')"
  assert_line --index 5 "$(printf 'ok unpark\t/out/walk-unpark.png')"
  assert_line --index 6 "host: undo"
  assert_line "$(printf 'ok return-no-why\t/out/walk-return-no-why.png')"
  assert_line "$(printf 'ok action-load\t/out/walk-action-load.png')"
  assert_line "$(printf 'ok bump\t/out/walk-bump.png')"
  assert_line "$(printf 'ok tag\t/out/walk-tag.png')"
  assert_line "$(printf 'ok return-why\t/out/walk-return-why.png')"
  refute_line --partial "run: agent-queue drop"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line "code: 0"
  assert_line "left: "
  assert_line "claude: gone"
}

@test "agent-web-shot --walk prints refused park and skips unpark when its claude cannot start, walks the item controls, and still removes the claude" {
  WALK_AUDIT=$ALL_AUDITED WALK_CLAUDE_FAIL="its pane never showed the answer sum=42" run walk
  assert_success
  assert_line "$(printf "refused park: the walk could not start its claude on agent-web's host: fleet-host-run razer-laptop: exit 1: its pane never showed the answer sum=42\t")"
  assert_line "$(printf 'skip unpark: park did not run\t')"
  assert_line "$(printf 'ok bump\t/out/walk-bump.png')"
  assert_line "host: undo"
  assert_line "code: 0"
  assert_line "claude: gone"
}

@test "agent-web-shot --walk skips unpark after a park that was not ok, and fails a session ok with no audit line for its own claude" {
  WALK_PAGE='{"park":{"refused":"busy mid-turn"}}' WALK_AUDIT=$ALL_AUDITED run walk
  assert_line "$(printf 'refused park: busy mid-turn\t/out/walk-park.png')"
  assert_line "$(printf "skip unpark: park was not ok, so there is nothing of the walk's to unpark\t")"
  assert_line "code: 0"
  WALK_AUDIT='{"at":NOW,"action":"session.parked","target":"lab/aw-walk-t:1","outcome":"ok"}
{"at":NOW,"action":"session.unparked","target":"aw-walk-t:%9","outcome":"ok"}' run walk
  assert_line "$(printf 'fail park: the page said done, but actions.jsonl has no session.park* line for aw-walk/aw-walk-t:1\t/out/walk-park.png')"
  assert_line "$(printf "skip unpark: park was not ok, so there is nothing of the walk's to unpark\t")"
  assert_line "code: 1"
  assert_line "claude: gone"
}

@test "agent-web-shot --walk signalled during park still removes its claude, the item and its row" {
  WALK_PAGE='{"park":"signal"}' run walk
  assert_line "code: exit: 143"
  assert_line "host: undo"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  assert_line "left: "
  assert_line "claude: gone"
}

@test "agent-web-shot --walk whose claude cannot be removed says what to run on agent-web's host and exits 1" {
  WALK_AUDIT=$ALL_AUDITED WALK_UNDO_FAIL=1 run walk
  assert_line --partial "could not remove its claude aw-walk/aw-walk-t (fleet-host-run razer-laptop: exit 1: left: ledger): on agent-web's host run tmux -L aw-walk kill-session -t aw-walk-t"
  assert_equal "$(grep -c '^host: undo$' <<<"$output")" 1
  assert_line "code: 1"
  assert_line "left: "
}

@test "the walk's claude start and undo scripts are each one exec bash -c of a body bash parses, quoting a name with a quote in it" {
  python3 -I - "$BATS_TEST_DIRNAME/../../.local/lib" "$BATS_TEST_TMPDIR" <<'PY'
import shlex, sys
sys.path.insert(0, sys.argv[1])
import agent_web_walk as w
for kind, make in (("start", w.claude_start_script), ("undo", w.claude_undo_script)):
    argv = shlex.split(make("aw-walk-t'x"))
    assert argv[:3] == ["exec", "bash", "-c"] and len(argv) == 4, (kind, argv[:3], len(argv))
    open(f"{sys.argv[2]}/{kind}.sh", "w").write(argv[3])
PY
  run bash -n "$BATS_TEST_TMPDIR/start.sh"
  assert_success
  run bash -n "$BATS_TEST_TMPDIR/undo.sh"
  assert_success
  run grep -c '/.local/bin/agent-core" live files' "$BATS_TEST_TMPDIR/start.sh"
  assert_output 1
}

@test "agent-web-shot --walk says a refusal with its reason and exits 1 on a control that showed neither, or an ok with no audit line for its own item or row" {
  WALK_AUDIT='{"at":NOW,"action":"item.bumped","target":"aw-walk-t","outcome":"ok"}
{"at":1,"action":"board.tagged","target":"- [ ] x <!-- id:ar-1 -->","outcome":"ok"}
{"at":NOW,"action":"board.tagged","target":"- [ ] y <!-- id:ar-10 -->","outcome":"ok"}' \
  WALK_PAGE='{"return-why":{"refused":"the item is not queued"},"return-no-why":{"fail":"Yes is enabled with no why typed"}}' run walk
  assert_line "$(printf 'refused return-why: the item is not queued\t/out/walk-return-why.png')"
  assert_line "$(printf 'fail return-no-why: Yes is enabled with no why typed\t/out/walk-return-no-why.png')"
  assert_line "$(printf 'ok bump\t/out/walk-bump.png')"
  assert_line --partial "fail tag: the page said done, but actions.jsonl has no board.tag* line for aw-walk-t or ar-1"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  assert_line "code: 1"
  assert_line "left: "
}

@test "agent-web-shot --walk says a control the browser failed as its fail, walks on, and still removes its item and row" {
  WALK_AUDIT=$ALL_AUDITED WALK_PAGE='{"bump":"raise","return-why":{"fail":"Yes said nothing"}}' run walk
  assert_line "$(printf 'fail bump: the browser failed it: the browser went away\t')"
  assert_line "$(printf 'ok tag\t/out/walk-tag.png')"
  assert_line "code: 1"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line "left: "
}

@test "agent-web-shot --walk from a session adds its item --running on the session's own tmux session, held, moves it to queued, tags its story row, and removes both" {
  TMUX=/tmp/tmux-1000/lab,123,0 WALK_TMUX_NAME=dotfiles-agent-7 WALK_CALLER=session WALK_AUDIT=$ALL_AUDITED run walk
  assert_line --partial "run: env -u CLAUDE_CODE_SESSION_ID agent-queue add --project agent-runtime --priority low --running --session lab:dotfiles-agent-7 --tags at:2099-01-01T00:00 --slug aw-walk-t"
  # with no Claude session id, so session outcomes never join the caller to the throwaway item
  # agent-web draws Return to board on a queued item only, and the move drops the session
  assert_line "run: agent-queue move aw-walk-t queued --if running"
  # notes files the walk item's story row at once (notes-admit-walk), so tag runs on it like the human's
  assert_line "$(printf 'ok tag\t/out/walk-tag.png')"
  assert_line "$(printf 'ok bump\t/out/walk-bump.png')"
  assert_line "$(printf 'ok return-why\t/out/walk-return-why.png')"
  refute_line --partial "skip tag"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line "code: 0"
  assert_line "left: "
}

@test "agent-web-shot --walk from a session whose move to queued fails cancels the item and drives nothing" {
  TMUX=/tmp/tmux-1000/lab,123,0 WALK_TMUX_NAME=dotfiles-agent-7 WALK_CALLER=session WALK_ROW= WALK_MOVE_FAIL=1 run walk
  assert_line "code: exit: agent-web-shot: --walk: refused setup: agent-queue move aw-walk-t queued exited 1: the queue lock is held"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  refute_line --partial "ok bump"
  assert_line "left: "
}

@test "agent-web-shot --walk from a session outside tmux, or a caller the queue does not pull, writes nothing" {
  TMUX= WALK_CALLER=session run walk
  assert_line --partial "code: exit: agent-web-shot: --walk: refused setup: this session is not in tmux"
  refute_line --partial "run: env -u CLAUDE_CODE_SESSION_ID agent-queue add"
  refute_line --partial "run: notes"
  WALK_CALLER=dispatch run walk
  assert_line --partial "code: exit: agent-web-shot: --walk: refused setup: the caller is dispatch"
  refute_line --partial "run: env -u CLAUDE_CODE_SESSION_ID agent-queue add"
  refute_line --partial "run: notes"
}

@test "agent-web-shot --walk cancels an item whose add filed no row, from either caller, and drops nothing" {
  WALK_ROW= run walk
  assert_line --partial "code: exit: agent-web-shot: --walk: refused setup: item aw-walk-t has no story row"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  refute_line --partial "run: notes"
  assert_line "left: "
  # a session's row the outbox kept is refused the same way, before any control runs
  TMUX=/tmp/tmux-1000/lab,123,0 WALK_TMUX_NAME=dotfiles-agent-7 WALK_CALLER=session WALK_ROW= run walk
  assert_line --partial "code: exit: agent-web-shot: --walk: refused setup: item aw-walk-t has no story row"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  refute_line --partial "ok bump"
  refute_line --partial "run: notes"
}

@test "agent-web-shot --walk fails the open when agent-web never shows its item, and still removes it" {
  WALK_SEEN=0 run walk
  assert_line --partial "fail open: agent-web never showed item aw-walk-t"
  assert_line "code: 1"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line "left: "
}

@test "agent-web-shot --walk opens its item only on a button the pipeline gives the queued state alone, not the running bar's (ar-10029)" {
  run python3 -I - "$BATS_TEST_DIRNAME/../../.local/lib" "$BATS_TEST_DIRNAME/../fixtures/factory/factory/factory.json" <<'PY'
import json, re, sys
sys.path.insert(0, sys.argv[1])
import agent_web_walk as w
# A bare [data-abn] passed the running bar (Comment, Stop and cancel), so return-no-why found no Return to board.
probe = w.SEEN_ITEM.removeprefix(w.PRELUDE)
print("bare: " + str("[data-abn]" in probe))
# action-load opens on a bar that failed its read: that line still counts as shown
print("not read: " + str("Actions not read" in probe))
for verb in re.findall(r'\[data-abn="([^"]+)"\]', probe):
    states = [s["id"] for s in json.load(open(sys.argv[2]))["pipeline"]["states"] if verb in s.get("actions", [])]
    print(f"{verb}: {' '.join(states)}")
PY
  assert_success
  assert_line "bare: False"
  assert_line "not read: True"
  assert_line "item-return: queued"
  assert_equal "${#lines[@]}" 3
}

@test "agent-web-shot --walk signalled during its add still cancels the item and drops the row the item names" {
  WALK_ADD_SIGNAL=1 run walk
  assert_line "code: exit: 143"
  refute_line "host: start"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line "left: "
}

@test "agent-web-shot --walk that cannot read the queue at cleanup still tries the cancel and says the item may be left" {
  WALK_AUDIT=$ALL_AUDITED WALK_LIST_FAIL=1 WALK_PAGE='{"return-why":{"fail":"Yes said nothing"}}' run walk
  assert_line --partial "could not read the queue (agent-queue list exited 1: store-sync lock held): cancelling aw-walk-t anyway"
  assert_line "run: agent-queue drop aw-walk-t --as moot --why agent-web-shot --walk: its own test item"
  assert_line "run: notes ptask agent-runtime --owner agent drop ar-1 --why agent-web-shot --walk: its own test item"
  assert_line --partial "aw-walk-t or its row is left: see above"
  assert_line "left: "
}

@test "agent-web-shot --walk's tag step opens the Board on the row's pinned id:= link and waits for the row at the priority its bump left" {
  run python3 -I - "$BATS_TEST_DIRNAME/../../.local/lib" <<'PY'
import sys, types
sys.path.insert(0, sys.argv[1])
import agent_web_walk as w
loaded, probes = [], []
class M:
    def __init__(self, bump):
        self.bump = bump
    def cmd(self, name, script=None, args=None, **_):
        if script == w.SEEN_ROW:
            probes.append(args[2:])
            return {"value": True}
        return {"value": self.bump if script == w.BUMP else {"ok": ""}}
rec = types.SimpleNamespace(slug="aw-walk-t", row="agent-runtime:ar-7")
for bump in ({"ok": ""}, {"refused": "no"}, {"fail": "never settled"}, None):
    walk = w.Walk(M(bump), rec, lambda h: loaded.append(h) or True, lambda n: f"/out/walk-{n}.png")
    walk.bump()
    print(walk.tag())
print("loaded: " + " ".join(sorted(set(loaded))))
print("probes: " + " ".join(str(p) for p in probes))
PY
  assert_success
  assert_line --index 0 "({'ok': ''}, '/out/walk-tag.png')"
  # A project's Rows open on `mine`; only the pinned id lists the agent's row there (hub-core table.rs on_chip)
  assert_line "loaded: projects/agent-runtime/rows?q=id:=ar-7"
  # agent-web's first read after the bump is its kept copy, the row's old line, which Save tags refuses
  assert_line "probes: ['ar-7', 'normal'] ['ar-7', 'low'] ['ar-7', None] ['ar-7', None]"
}

@test "agent-web-shot --walk's action-load clears the kept rows on the walk's own host, after the step before left the browser on another site's (ar-10021)" {
  run python3 -I - "$BATS_TEST_DIRNAME/../../.local/lib" <<'PY'
import sys, types
sys.path.insert(0, sys.argv[1])
import agent_web_walk as w
# A browser with localStorage per host: tag ends on the Board, the work site's, and both hosts keep
# /api/action's rows. The item's bar says not read only when its host keeps no rows and the read is refused.
class M:
    def __init__(self):
        self.host, self.ctx, self.refused = "work", "content", False
        self.kept = {"agents": True, "work": True}
    def cmd(self, name, script=None, args=None, value=None, **_):
        if name == "Marionette:SetContext":
            self.ctx = value
        elif self.ctx == "chrome":
            self.refused = script == w.BREAK
        elif script == w.DROP_KEPT:
            self.kept[self.host] = False
        elif script == w.NOT_READ:
            ok = self.refused and not self.kept[self.host]
            return {"value": {"seen": "Actions not read"} if ok else {"fail": "the bar reads Start now"}}
        return {"value": {"ok": ""}}
m = M()
def ready(h):
    m.host = "agents"  # the walk's base: every hash it loads opens there
    return True
rec = types.SimpleNamespace(slug="aw-walk-t", row="agent-runtime:ar-7")
print(w.Walk(m, rec, ready, lambda n: f"/out/walk-{n}.png").action_load())
print("refused after:", m.refused)
PY
  assert_success
  assert_line "({'ok': ''}, '/out/walk-action-load.png')"
  assert_line "refused after: False"
}
