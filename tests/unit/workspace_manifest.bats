#!/usr/bin/env bats
# .local/src/Cargo.toml is the one home of outside crates' versions and of every crate's lint levels (ar-12898, ar-13095).
# Cargo accepts a version in a member as well, and a new crate that inherits no lints says nothing, so this fails both.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

# strays SRC -> one "<member>: <reason>" line per dependency or lint level declared outside the workspace manifest, and
# one per workspace version no member takes; exit 1 when it printed any.
strays() {
  python3 -I - "$1" <<'PY'
import pathlib, sys, tomllib

src = pathlib.Path(sys.argv[1])
load = lambda p: tomllib.loads(p.read_text())
ws = load(src / "Cargo.toml")["workspace"]
out, used = [], set()
for m in ws["members"]:
    man = load(src / m / "Cargo.toml")
    for t in [man, *man.get("target", {}).values()]:
        for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
            for name, d in t.get(kind, {}).items():
                if isinstance(d, dict) and d.get("workspace"):
                    used.add(name)
                elif not isinstance(d, dict) or "path" not in d or "version" in d:
                    out.append(f"{m}: {name} names its own version, which belongs in [workspace.dependencies]")
    lints = man.get("lints", {})
    if set(lints) - {"workspace"}:
        out.append(f"{m}: [lints] sets its own levels, which belong in [workspace.lints]")
    if not lints.get("workspace"):
        out.append(f"{m}: takes no workspace lint level, so it sets [lints] workspace = true")
out += [f"workspace: no member takes {n}" for n in sorted(set(ws["dependencies"]) - used)]
print("\n".join(out), end="")
sys.exit(bool(out))
PY
}

@test "every member takes outside versions, and its lint levels, from the workspace manifest" {
  run strays "$ROOT/.local/src"
  assert_success
  assert_output ''
}

@test "negative control: a member's own version, in any dependency table, its own lint level, a crate that inherits none and an unused version are named" {
  local src="$BATS_TEST_TMPDIR/src"
  mkdir -p "$src/lib" "$src/tool"
  printf '[workspace]\nmembers = ["lib", "tool"]\n[workspace.dependencies]\nserde = "1"\n' >"$src/Cargo.toml"
  printf '[dependencies]\nserde.workspace = true\n[lints]\nworkspace = true\n' >"$src/lib/Cargo.toml"
  printf '[dependencies]\nlib = { path = "../lib" }\n[lints]\nworkspace = true\n' >"$src/tool/Cargo.toml"
  run strays "$src"
  assert_success
  printf '[workspace]\nmembers = ["lib", "tool"]\n[workspace.dependencies]\nserde = "1"\nold = "1"\n' >"$src/Cargo.toml"
  printf '[dependencies]\nserde = "1"\n[target."cfg(unix)".dependencies]\nlibc = { version = "0.2" }\n[lints.rust]\ndead_code = "warn"\n' >"$src/lib/Cargo.toml"
  printf '[dev-dependencies]\nserde.workspace = true\ntoml = "0.8"\n' >"$src/tool/Cargo.toml"
  run strays "$src"
  assert_failure
  assert_output - <<'OUT'
lib: serde names its own version, which belongs in [workspace.dependencies]
lib: libc names its own version, which belongs in [workspace.dependencies]
lib: [lints] sets its own levels, which belong in [workspace.lints]
lib: takes no workspace lint level, so it sets [lints] workspace = true
tool: toml names its own version, which belongs in [workspace.dependencies]
tool: takes no workspace lint level, so it sets [lints] workspace = true
workspace: no member takes old
OUT
}

# unlinted SRC INPUTS -> one line per member whose clippy.toml has no row in INPUTS (tests/rust-inputs.txt), so a change
# to that file would lint every crate but it: the workspace's for fleet-base and the crates on it, agent-core's for the
# rest (agent-core holds its own). Exit 1 when it printed any.
unlinted() {
  python3 -I - "$1" "$2" <<'PY'
import pathlib, sys, tomllib

src = pathlib.Path(sys.argv[1])
rows = {tuple(l.split()) for l in pathlib.Path(sys.argv[2]).read_text().splitlines() if l and not l.startswith("#")}
load = lambda p: tomllib.loads(p.read_text())
out = []
for m in load(src / "Cargo.toml")["workspace"]["members"]:
    man = load(src / m / "Cargo.toml")
    on_base = m == "fleet-base" or any("fleet-base" in man.get(f"{k}dependencies", {}) for k in ("", "dev-", "build-"))
    want = (f".local/src/{m}", ".local/src/clippy.toml" if on_base else ".local/src/agent-core/clippy.toml")
    if m != "agent-core" and want not in rows:
        out.append(" ".join(want))
print("\n".join(out), end="")
sys.exit(bool(out))
PY
}

@test "every member is linted again when its clippy.toml changes" {
  run unlinted "$ROOT/.local/src" "$ROOT/tests/rust-inputs.txt"
  assert_success
  assert_output ''
}

@test "negative control: a crate on fleet-base, or off it, with no clippy.toml row is named" {
  local src="$BATS_TEST_TMPDIR/src"
  mkdir -p "$src/fleet-base" "$src/on" "$src/off"
  printf '[workspace]\nmembers = ["fleet-base", "on", "off"]\n' >"$src/Cargo.toml"
  : >"$src/fleet-base/Cargo.toml"
  printf '[dependencies]\nfleet-base = { path = "../fleet-base" }\n' >"$src/on/Cargo.toml"
  : >"$src/off/Cargo.toml"
  printf '.local/src/fleet-base .local/src/clippy.toml\n' >"$src/rows"
  run unlinted "$src" "$src/rows"
  assert_failure
  assert_output - <<'OUT'
.local/src/on .local/src/clippy.toml
.local/src/off .local/src/agent-core/clippy.toml
OUT
}
