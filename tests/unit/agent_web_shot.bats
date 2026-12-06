#!/usr/bin/env bats
# agent-web-shot: which tabs --every-tab shoots, read from an app.js. tab_list is pure, so no
# Firefox and no server: the app.js below is the shape assets.rs writes.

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
