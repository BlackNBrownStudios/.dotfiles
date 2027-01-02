#!/usr/bin/env bats
# The store registry (.config/agent-stores/stores.json), its shell resolver (.local/lib/agent-store.sh,
# store_dir) and its check (.local/bin/agent-store-check). The check's run over the real tree is in
# integ/tree_scans.bats; these are its negative controls, each on a small repo built here.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  LIB="$REPO_ROOT/.local/lib/agent-store.sh"
  CHECK="$REPO_ROOT/.local/bin/agent-store-check"
  R="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$R/.config/agent-stores" "$R/.local/bin" "$R/.local/src/tool/tests"
  git -C "$R" init -q
  cat >"$R/.config/agent-stores/stores.json" <<'JSON'
{"extra_writers_pinned": 1, "no_writer_pinned": 0, "paths_pinned": 1, "stores": {
  "holds": {"writer": ".local/bin/agent-hold", "holds": "one file per hold"},
  "plans": {"writers": [".local/bin/agent-hold", ".local/bin/doc-only"], "holds": "plans", "lazy": true}}}
JSON
  printf '#!/usr/bin/env bash\nd="${AGENT_HOLD_DIR:-$HOME/.agent/holds}"\n' >"$R/.local/bin/agent-hold"
  # A test file and a comment spell the home too, and neither counts.
  printf 'x="$HOME/.agent/holds"\n' >"$R/.local/src/tool/tests/t.sh"
  printf '#!/bin/sh\n# lives in ~/.agent/holds\n' >"$R/.local/bin/doc-only"
  stage
  unset AGENT_STORE_DIR AGENT_STORES_REGISTRY
}

stage() { git -C "$R" add -A; }

# writer <path> -> a script at <path> in the fixture repo that resolves `holds` for writing.
writer() {
  mkdir -p "$(dirname "$R/$1")"
  printf '#!/usr/bin/env bash\n. "%s"\nstore_dir holds --write\n' "$LIB" >"$R/$1"
  chmod +x "$R/$1"
}

@test "store_dir resolves a registered store under AGENT_STORE_DIR and refuses one the registry lacks" {
  export AGENT_STORE_DIR="$BATS_TEST_TMPDIR/store"
  run bash -c ". '$LIB' && store_dir holds"
  assert_success
  assert_output "$AGENT_STORE_DIR/holds"
  run bash -c ". '$LIB' && store_dir no-such-store"
  assert_failure 2
  assert_output --partial "no store 'no-such-store'"
}

@test "store_dir --write answers only the store's declared writer" {
  export AGENT_STORES_REGISTRY="$R/.config/agent-stores/stores.json" AGENT_STORE_DIR="$BATS_TEST_TMPDIR/store"
  writer .local/bin/agent-hold
  run "$R/.local/bin/agent-hold"
  assert_success
  assert_output "$AGENT_STORE_DIR/holds"
  writer .local/bin/other
  run "$R/.local/bin/other"
  assert_failure 3
  assert_output --partial "does not write 'holds'; its writer is .local/bin/agent-hold"
  # A file whose name only ends like the writer's is not it.
  writer .local/bin/not-agent-hold
  run "$R/.local/bin/not-agent-hold"
  assert_failure 3
}

@test "the real registry refuses store_dir holds --write from a file that is not agent-hold" {
  printf '. "%s"\nstore_dir holds --write\n' "$LIB" >"$BATS_TEST_TMPDIR/sneaky.sh"
  run bash "$BATS_TEST_TMPDIR/sneaky.sh"
  assert_failure 3
  assert_output --partial "its writer is .local/src/fleet/src/hold/mod.rs"
}

@test "agent-store-check passes the fixture: one file spells the home, pinned 1" {
  run "$CHECK" check --registry --names --paths --root "$R"
  assert_success
  assert_output --partial "1 files spell a store path (pinned 1)"
}

@test "--writes passes the declared writer's store_dir holds --write and fails a non-writer's, in shell, Python and Rust" {
  # Negative control: the writer's own write call, a read call and a name that is not a literal pass.
  writer .local/bin/agent-hold
  printf 'd="$(store_dir holds)"\nstore_dir "$name" --write\nstore_dir holds --write-only\n' >"$R/.local/bin/reader"
  printf 'from agent_store import store_dir\nd = store_dir("holds")\ne = store_dir(name, write=True)\n' >"$R/.local/src/tool/read.py"
  stage
  run "$CHECK" check --writes --root "$R"
  assert_success
  writer .local/bin/other
  printf 'from agent_store import store_dir\nd = store_dir("holds", write=True)\n' >"$R/.local/src/tool/w.py"
  printf 'd = store_dir(name="holds", write=True,)\n' >"$R/.local/src/tool/kw.py"
  mkdir -p "$R/.local/src/tool/src"
  printf 'let d = agent_core::store_write_dir!(\n    "holds"\n)?;\n' >"$R/.local/src/tool/src/w.rs"
  printf 'store_dir nosuch --write\n' >"$R/.local/bin/unknown"
  stage
  run "$CHECK" check --writes --root "$R"
  assert_failure 1
  assert_output --partial "FAIL .local/bin/other: resolves 'holds' for writing, but its writer is .local/bin/agent-hold"
  assert_output --partial "FAIL .local/src/tool/w.py: resolves 'holds' for writing"
  assert_output --partial "FAIL .local/src/tool/kw.py: resolves 'holds' for writing"
  assert_output --partial "FAIL .local/src/tool/src/w.rs: resolves 'holds' for writing"
  assert_output --partial "FAIL .local/bin/unknown: resolves 'nosuch' for writing, but .config/agent-stores/stores.json has no such store"
  refute_output --partial "agent-hold: resolves"
  refute_output --partial "reader: resolves"
  refute_output --partial "read.py: resolves"
}

@test "--writes is part of the default check, and a writer of many stores passes for each" {
  writer .local/bin/doc-only
  printf 'store_dir plans --write\n' >>"$R/.local/bin/doc-only"
  stage
  run "$CHECK" check --root "$R" --store "$BATS_TEST_TMPDIR/none"
  assert_failure 1
  assert_output --partial "FAIL .local/bin/doc-only: resolves 'holds' for writing"
  refute_output --partial "'plans' for writing"
}

@test "a new file spelling .agent/holds fails the pin, and one fewer asks to lower it" {
  printf 'cat "$HOME/.agent/holds/x"\n' >"$R/.local/bin/new-reader"
  stage
  run "$CHECK" check --paths --root "$R"
  assert_failure
  assert_output --partial "2 files spell a ~/.agent path, pinned 1: resolve the store with store_dir"
  assert_output --partial "store_dir (.local/lib/agent_store.py)"
  git -C "$R" rm -q --cached .local/bin/new-reader .local/bin/agent-hold
  run "$CHECK" check --paths --root "$R"
  assert_failure
  assert_output --partial "lower paths_pinned"
}

# reg <jq filter> -> the fixture registry, rewritten by the filter.
reg() {
  local f="$R/.config/agent-stores/stores.json"
  jq "$1" "$f" >"$f.new" && mv "$f.new" "$f"
}

@test "--writers fails a second writer added to a store and a new store with none, and asks to lower a pin above the count" {
  run "$CHECK" check --writers --root "$R"
  assert_success
  # A second writer on a store that had one, and a third on one that had two.
  reg '.stores.holds = {"writers": [".local/bin/agent-hold", ".local/bin/doc-only"], "holds": "x"} | .stores.plans.writers += [".local/bin/agent-hold"]'
  run "$CHECK" check --writers --root "$R"
  assert_failure
  assert_output --partial "FAIL 3 writers past a store's first, pinned 1: a store gets one writer"
  reg '.stores.legacy = {"writers": [], "holds": "x"}'
  run "$CHECK" check --writers --root "$R"
  assert_failure
  assert_output --partial "FAIL 1 stores name no writer, pinned 0: name the file that writes"
  # Debt paid down: one writer each and no writer-less store leaves a pin above its count.
  reg 'del(.stores.legacy) | .stores.holds = {"writer": ".local/bin/agent-hold", "holds": "x"} | .stores.plans = {"writer": ".local/bin/doc-only", "holds": "x"}'
  run "$CHECK" check --writers --root "$R"
  assert_failure
  assert_output --partial "FAIL 0 writers past a store's first, pinned 1: lower extra_writers_pinned"
  refute_output --partial "no writer"
}

@test "--bash fails a shell writer of a store that bash_writers does not list, and passes it listed with a why (ar-8114)" {
  # Negative control: agent-hold is a shell file the registry names as a writer, and it is listed.
  reg '.bash_writers = {".local/bin/agent-hold": "one file a hold"} | .stores.plans.writers = [".local/bin/agent-hold"]'
  printf '#!/usr/bin/env bash\nd="$(store_dir holds)"\ncat "$d/x" >/tmp/y 2>&1\ncp "$d/x" /tmp/z\nsed -n 1p "$d/x"\nd=$(mktemp -d)\nrm -rf "$d"\n' >"$R/.local/bin/reader"
  printf 'from agent_store import store_dir\nd = store_dir("holds", write=True)\n' >"$R/.local/src/tool/w.py"
  stage
  run "$CHECK" check --bash --root "$R"
  assert_success
  writer .local/bin/other
  stage
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_line --partial "FAIL .local/bin/other: a shell file writes the store 'holds'"
  assert_equal "${#lines[@]}" 1
  # It is part of the default check.
  run "$CHECK" check --root "$R" --store "$BATS_TEST_TMPDIR/none"
  assert_line --partial "FAIL .local/bin/other: a shell file writes the store 'holds'"
  reg '.bash_writers[".local/bin/other"] = "  "'
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_output "FAIL .local/bin/other: in bash_writers with no why"
  reg '.bash_writers[".local/bin/other"] = "glue around git"'
  run "$CHECK" check --bash --root "$R"
  assert_success
}

@test "--bash fails a shell file that resolves a store for reading and writes into it, listed or not (ar-8114)" {
  reg '.bash_writers = {".local/bin/agent-hold": "one file a hold"} | .stores.plans.writers = [".local/bin/agent-hold"]'
  local sh='#!/usr/bin/env bash\n'
  printf "$sh"'echo x >>"$(store_dir holds)/x"\n' >"$R/.local/bin/w-direct"
  printf "$sh"'d="${H_DIR:-$(store_dir holds)}"\nf="$d/sub"\nmkdir -p "$f"\n' >"$R/.local/bin/w-var"
  printf "$sh"'s="$(store_root)"\nmv /tmp/x "$s/holds/x"\n' >"$R/.local/bin/w-root"
  printf "$sh"'d="$(store_dir holds)"\ncp /tmp/x \\\n  "$d/x"\n' >"$R/.local/bin/w-cp"
  printf 'f() {\n  local d; d="$(agent-core store dir holds)"\n  sed -i s/a/b/ "$d/x"\n}\n' >"$R/.local/src/tool/w-sed.sh"
  # A redirect's descriptor is no operand, and a loop over a store's files holds paths in it.
  printf "$sh"'d="$(store_dir holds)"\ncp /tmp/x "$d/x" 2>/dev/null || true\n' >"$R/.local/bin/w-fd"
  printf "$sh"'d="$(store_dir holds)"\nfor f in "$d"/*; do rm -f "$f"; done\n' >"$R/.local/bin/w-loop"
  stage
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  for f in bin/w-direct bin/w-var bin/w-root bin/w-cp bin/w-fd bin/w-loop src/tool/w-sed.sh; do
    assert_line --partial "FAIL .local/$f: a shell file writes the store 'holds' (\`"
  done
  assert_equal "${#lines[@]}" 7
  # Listing one does not make it a writer: the store still has to name it.
  git -C "$R" rm -q --cached .local/bin/w-var .local/bin/w-root .local/bin/w-cp .local/bin/w-fd .local/bin/w-loop .local/src/tool/w-sed.sh
  reg '.bash_writers[".local/bin/w-direct"] = "glue"'
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_output --partial "FAIL .local/bin/w-direct: writes the store 'holds'"
  assert_output --partial "which does not name it as a writer"
}

@test "--readers fails a code file that reads an opted-in store outside its owner, and passes it listed with a why (ar-8468)" {
  # Negative control: the owner's own directory and a store that lists no readers never fail.
  mkdir -p "$R/.local/src/owner/src/mod" "$R/.local/src/other/src"
  printf 'fn w() { let _ = store::path("holds"); }\n' >"$R/.local/src/owner/src/mod/mod.rs"
  reg '.stores.holds.writers = [".local/bin/agent-hold", ".local/src/owner/src/mod/w.rs"] | del(.stores.holds.writer) | .stores.holds.readers = {} | .extra_writers_pinned = 2'
  printf 'fn w() {}\n' >"$R/.local/src/owner/src/mod/w.rs"
  printf 'x=$(store_dir plans)\n' >"$R/.local/bin/plans-reader"
  stage
  run "$CHECK" check --readers --root "$R"
  assert_success
  local spell
  for spell in 'x=$HOME/.agent/holds' 'x=$(store_dir holds)' 'x=${AGENT_HOLDS_DIR:-none}'; do
    printf '#!/usr/bin/env bash\n%s\n' "$spell" >"$R/.local/bin/second"
    stage
    run "$CHECK" check --readers --root "$R"
    assert_failure 1
    assert_line --partial "FAIL .local/bin/second: reads the store 'holds' outside its owner"
    assert_equal "${#lines[@]}" 1
  done
  printf 'fn r() { let d = agent_core::store::env_dir("AGENT_HOLDS_DIR", "holds"); }\n' >"$R/.local/src/other/src/r.rs"
  rm "$R/.local/bin/second"
  stage
  run "$CHECK" check --readers --root "$R"
  assert_failure 1
  assert_line --partial "FAIL .local/src/other/src/r.rs: reads the store 'holds'"
  reg '.stores.holds.readers = {".local/src/other/src/r.rs": "  "}'
  run "$CHECK" check --readers --root "$R"
  assert_line "FAIL .local/src/other/src/r.rs: in stores.holds.readers with no why"
  reg '.stores.holds.readers = {".local/src/other/src/r.rs": "counts the records"}'
  run "$CHECK" check --readers --root "$R"
  assert_success
  # A listed file that stopped reading the store is stale.
  printf 'fn r() {}\n' >"$R/.local/src/other/src/r.rs"
  stage
  run "$CHECK" check --readers --root "$R"
  assert_failure 1
  assert_line --partial "FAIL .local/src/other/src/r.rs: in stores.holds.readers, but no code file there reads the store"
  # It is part of the default check.
  run "$CHECK" check --root "$R"
  assert_failure 1
  assert_output --partial "stores.holds.readers"
}

@test "--bash fails a stale bash_writers line, and reads a private writer only where the overlay is (ar-8114)" {
  export DOTFILES_PRIVATE="$BATS_TEST_TMPDIR/private"
  reg '.bash_writers = {".local/bin/agent-hold": "x", ".local/bin/gone": "x", "private:bin/p": "x", "private:bin/none": "x"}
    | .stores.plans.writers = ["private:bin/p", "private:bin/py"]'
  # No overlay: the line stands while a store names the file, and a writer it cannot read is not failed.
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_line "FAIL .local/bin/gone: in bash_writers, but no shell file there writes a store: delete its line"
  assert_line --partial "FAIL private:bin/none: in bash_writers, but"
  assert_equal "${#lines[@]}" 2
  reg 'del(.bash_writers[".local/bin/gone"], .bash_writers["private:bin/none"], .bash_writers["private:bin/p"])'
  mkdir -p "$DOTFILES_PRIVATE/bin"
  git -C "$DOTFILES_PRIVATE" init -q
  printf '#!/bin/sh\n' >"$DOTFILES_PRIVATE/bin/p"
  printf '#!/usr/bin/env python3\n' >"$DOTFILES_PRIVATE/bin/py"
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_line --partial "FAIL private:bin/p: a shell file writes the store 'plans'"
  assert_equal "${#lines[@]}" 1
  reg '.bash_writers = ["x"]'
  run "$CHECK" check --bash --root "$R"
  assert_failure 1
  assert_output --partial "bash_writers is not an object"
}

@test "--registry fails a missing, negative or true pin" {
  reg 'del(.extra_writers_pinned) | .no_writer_pinned = -1 | .paths_pinned = true'
  run "$CHECK" check --registry --root "$R"
  assert_failure
  assert_output --partial "extra_writers_pinned is missing or not a count"
  assert_output --partial "no_writer_pinned is missing or not a count"
  assert_output --partial "paths_pinned is missing or not a count"
}

@test "the paths count catches \"\$HOME\"/.agent, an interpolated home and a \".agent/<store>\" string, and passes a plain .agent word" {
  printf 'ls "$HOME"/.agent/holds/*.md\n' >"$R/.local/bin/quoted-home"
  printf 'p = os.path.join(HOME, ".agent/holds")\n' >"$R/.local/src/tool/joined.py"
  printf 'echo "an .agent dir"\n' >"$R/.local/bin/word-only"
  # An interpolated home: a Python f-string and a Rust format!.
  printf 'd = env.get("X", f"{home}/.agent/holds")\n' >"$R/.local/src/tool/fstring.py"
  printf 'let d = format!("{}/.agent/holds", home);\n' >"$R/.local/src/tool/fmt.rs"
  stage
  run "$CHECK" files --root "$R"
  assert_success
  assert_output --partial ".local/bin/quoted-home"
  assert_output --partial ".local/src/tool/joined.py"
  assert_output --partial ".local/src/tool/fstring.py"
  assert_output --partial ".local/src/tool/fmt.rs"
  refute_output --partial ".local/bin/word-only"
}

@test "settings.json, whose permission globs cannot call a helper, is left out of the paths count but not of --names" {
  mkdir -p "$R/.claude/fleet"
  printf '{"deny": ["Edit(~/.agent/holds/**)", "Edit(~/.agent/nostore/**)"]}\n' >"$R/.claude/fleet/settings.json"
  stage
  run "$CHECK" files --root "$R"
  refute_output --partial ".claude/fleet/settings.json"
  run "$CHECK" check --names --root "$R"
  assert_failure
  assert_output --partial "nostore: spelled in .claude/fleet/settings.json"
}

@test "a store name the code spells but the registry lacks fails --names, in any spelling" {
  printf 'd = home().join(".agent").join("ledger");\n' >"$R/.local/src/tool/a.rs"
  printf 'p = Path.home() / ".agent" / "tally"\n' >"$R/.local/src/tool/b.py"
  printf 'cat ~/.agent/foo/x\n' >"$R/.local/bin/c"
  # agent-core's literal resolvers panic on an unregistered name, so --names reads their names too.
  printf 'let a = store::path("p1");\nlet b = agent_core::store::env_dir("X_DIR", "e1");\nlet c = store::under(Path::new(h), "u1");\nlet d = agent_core::store_write_dir!("w1");\nlet e = store::path("holds");\n' >"$R/.local/src/tool/d.rs"
  # rustfmt wraps a long call's arguments onto lines of their own.
  printf 'let f = agent_core::store::env_dir(\n    "SOME_LONG_DIR",\n    "e2",\n);\n' >"$R/.local/src/tool/f.rs"
  # The name is the last argument, whatever the ones before it hold.
  printf 'let g = store::under(Path::new("/h"), "u2");\nlet h = store::env_dir(VAR, "e3");\n' >"$R/.local/src/tool/h.rs"
  stage
  run "$CHECK" check --names --root "$R"
  assert_failure
  assert_output --partial "ledger: spelled in .local/src/tool/a.rs"
  assert_output --partial "tally: spelled in .local/src/tool/b.py"
  assert_output --partial "foo: spelled in .local/bin/c"
  for n in p1 e1 u1 w1; do assert_output --partial "$n: spelled in .local/src/tool/d.rs"; done
  assert_output --partial "e2: spelled in .local/src/tool/f.rs"
  assert_output --partial "u2: spelled in .local/src/tool/h.rs"
  assert_output --partial "e3: spelled in .local/src/tool/h.rs"
  refute_output --partial "holds: spelled"
}

@test "--names fails a panicking resolver called with a name that is not a literal, and passes dir with one" {
  printf 'let a = store::path(NAME);\nlet b = agent_core::store::env_dir("X_DIR", name);\nlet c = store::under(\n    home,\n    STORE,\n);\nlet d = store::dir(name)?;\nlet e = store::path("holds");\n' >"$R/.local/src/tool/g.rs"
  stage
  run "$CHECK" check --names --root "$R"
  assert_failure
  assert_output --partial ".local/src/tool/g.rs:1: a store resolver called with a name that is not a string literal"
  assert_output --partial ".local/src/tool/g.rs:2: a store resolver"
  assert_output --partial ".local/src/tool/g.rs:3: a store resolver"
  refute_output --partial "g.rs:6"
  refute_output --partial "g.rs:7"
}

@test "a Rust file's test module is test text: its store paths count for neither --paths nor --names" {
  mkdir -p "$R/.local/src/tool/src"
  printf 'pub fn f() {}\n\n#[cfg(test)]\nmod tests {\n    const P: &str = "~/.agent/nostore/x";\n}\n' >"$R/.local/src/tool/src/lib.rs"
  # A #[cfg(test)] helper among the code is not the test module: the code below it still counts.
  printf '#[cfg(test)]\nfn helper() {}\nconst Q: &str = "~/.agent/holds";\n' >"$R/.local/src/tool/src/other.rs"
  # An out-of-line `mod tests;` is a file of its own: the code below it still counts.
  printf '#[cfg(test)]\nmod tests;\nconst Q: &str = "~/.agent/holds";\n' >"$R/.local/src/tool/src/split.rs"
  stage
  run "$CHECK" files --root "$R"
  assert_success
  refute_output --partial "tool/src/lib.rs"
  assert_output --partial "tool/src/other.rs"
  assert_output --partial "tool/src/split.rs"
  run "$CHECK" check --names --root "$R"
  assert_success
}

@test "--registry fails a writer that does not exist, two writer keys, and no holds line" {
  cat >"$R/.config/agent-stores/stores.json" <<'JSON'
{"extra_writers_pinned": 0, "no_writer_pinned": 1, "paths_pinned": 1, "stores": {
  "holds": {"writer": ".local/bin/gone", "holds": "x"},
  "both": {"writer": ".local/bin/agent-hold", "writers": [], "holds": "x"},
  "mute": {"writers": []}}}
JSON
  run "$CHECK" check --registry --root "$R"
  assert_failure
  assert_output --partial "holds: writer .local/bin/gone does not exist"
  assert_output --partial "both: needs exactly one of writer or writers"
  assert_output --partial "mute: says nothing of what it holds"
}

@test "--dirs fails a new store dir with no registry line and a line with no dir, unless lazy" {
  S="$BATS_TEST_TMPDIR/store"
  mkdir -p "$S/holds" "$S/.sync"
  run "$CHECK" check --dirs --root "$R" --store "$S"
  assert_success
  mkdir "$S/foo"
  rmdir "$S/holds"
  run "$CHECK" check --dirs --root "$R" --store "$S"
  assert_failure
  assert_output --partial "foo: in $S but not in .config/agent-stores/stores.json"
  assert_output --partial "holds: in .config/agent-stores/stores.json but not in $S"
  refute_output --partial "plans:"
  run "$CHECK" check --dirs --root "$R" --store "$BATS_TEST_TMPDIR/none"
  assert_success
  assert_output --partial "skip dirs"
}

# sync_commit <host> <path>...: append a line to each path in the live store $S and commit it as <host>'s store-sync.
sync_commit() {
  local h="$1" p; shift
  for p in "$@"; do mkdir -p "$S/$(dirname "$p")"; echo "$h $RANDOM" >>"$S/$p"; done
  git -C "$S" add -A
  git -C "$S" -c user.name=t -c user.email=t@example.invalid commit -qm "$h store-sync all 2026-12-21_01:00:00"
}

@test "--merges fails a file two machines modified with no merge rule, and passes one with a rule, one machine's, an untracked one and a hand commit's (ar-11122)" {
  S="$BATS_TEST_TMPDIR/store"
  git init -q "$S"
  printf 'd/ruled merge=union\nd/person merge=text\n' >"$S/.gitattributes"
  sync_commit h1 d/bare d/ruled d/person d/one d/gone d/hand "d/a b"
  # Making a file is not modifying it: h1 made each, and h2 alone has modified it so far.
  sync_commit h2 d/bare d/ruled d/person d/one d/gone "d/a b"
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_success
  sync_commit h1 d/bare d/ruled d/person d/gone d/hand "d/a b"
  # A commit made by hand names no machine, so d/hand has one machine's edits.
  echo x >>"$S/d/hand"
  git -C "$S" -c user.name=t -c user.email=t@example.invalid commit -qam "watches: a hand edit"
  git -C "$S" rm -q --cached d/gone
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_failure 1
  assert_line --partial "FAIL d/bare: modified by h1, h2 in the last 7 days with no merge rule"
  assert_line --partial "FAIL d/a b: modified by h1, h2"
  assert_equal "${#lines[@]}" 2
  # The rule the failure asks for, in the clone's info/attributes as store-sync writes it, clears it.
  printf 'd/* merge=lease\n' >>"$S/.git/info/attributes"
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_success
}

@test "--merges reads 7 days of history, skips a store that is no git clone, and stops on a git that fails (ar-11122)" {
  S="$BATS_TEST_TMPDIR/store"
  git init -q "$S"
  export GIT_COMMITTER_DATE="$(date -d '8 days ago' '+%Y-%m-%dT%H:%M:%S')"
  sync_commit h1 d/old
  sync_commit h1 d/old
  sync_commit h2 d/old
  unset GIT_COMMITTER_DATE
  sync_commit h1 d/old
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_success
  sync_commit h2 d/old
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_failure 1
  assert_output --partial "FAIL d/old: modified by h1, h2"
  mkdir "$BATS_TEST_TMPDIR/plain"
  run "$CHECK" check --merges --root "$R" --store "$BATS_TEST_TMPDIR/plain"
  assert_success
  assert_output --partial "skip merges"
  echo garbage >"$S/.git/HEAD"
  run "$CHECK" check --merges --root "$R" --store "$S"
  assert_failure 2
}

@test "count reads the writers: one, many, none" {
  run "$CHECK" count --root "$R"
  assert_success
  assert_output "stores=2 one_writer=1 many_writers=1 extra_writers=1 extra_writers_pinned=1 no_writer=0 no_writer_pinned=0 paths=1 paths_pinned=1"
}

@test "agent_store.py: store_dir resolves like the shell helper, and write=True answers only the declared writer" {
  export AGENT_STORES_REGISTRY="$R/.config/agent-stores/stores.json" AGENT_STORE_DIR="$BATS_TEST_TMPDIR/store"
  py() {
    mkdir -p "$(dirname "$R/$1")"
    printf 'import sys\nsys.path.insert(0, "%s")\nfrom agent_store import store_dir, StoreError\ntry:\n    print(store_dir(sys.argv[1], write=sys.argv[2] == "w"))\nexcept StoreError as e:\n    print(e)\n    sys.exit(3)\n' "$REPO_ROOT/.local/lib" >"$R/$1"
  }
  py .local/bin/agent-hold
  run python3 "$R/.local/bin/agent-hold" holds w
  assert_success
  assert_output "$AGENT_STORE_DIR/holds"
  py .local/bin/other
  run python3 "$R/.local/bin/other" holds r
  assert_success
  assert_output "$AGENT_STORE_DIR/holds"
  run python3 "$R/.local/bin/other" holds w
  assert_failure 3
  assert_output --partial "does not write 'holds'; its writer is .local/bin/agent-hold"
  run python3 "$R/.local/bin/other" no-such-store r
  assert_failure 3
  assert_output --partial "no store 'no-such-store'"
}

@test "agent_store.py: a registry entry that is not an object raises StoreError from store_dir and store_under (ar-13038)" {
  export AGENT_STORES_REGISTRY="$R/.config/agent-stores/stores.json"
  probe() {
    python3 -c 'import sys
sys.path.insert(0, sys.argv[1])
from agent_store import store_dir, store_under, StoreError
for f in (lambda: store_dir("holds"), lambda: store_under("/h", "holds")):
    try:
        f()
        print("resolved")
    except StoreError as e:
        print("StoreError:", e)' "$REPO_ROOT/.local/lib"
  }
  for v in '"x"' '["a"]'; do
    reg ".stores.holds = $v"
    run probe
    assert_success
    assert_line --index 0 "StoreError: store 'holds' in $AGENT_STORES_REGISTRY is not an object: give it a writer and a holds line"
    assert_line --index 1 --partial "StoreError: store 'holds' in"
  done
}

@test "store_dir reads a registry named after the file loaded, and one the primed table lacks (ar-8600)" {
  run bash -c ". '$LIB' && AGENT_STORES_REGISTRY='$R/.config/agent-stores/stores.json' store_dir holds && AGENT_STORES_REGISTRY='$R/.config/agent-stores/stores.json' store_dir plans"
  assert_success
  assert_line --partial "/holds"
  assert_line --partial "/plans"
  run bash -c ". '$LIB' && AGENT_STORES_REGISTRY='$R/.config/agent-stores/stores.json' store_dir nope"
  assert_failure 2
}

@test "agent-store.sh loads even when _AGENT_STORE_LIB is inherited with no functions behind it (ar-8600)" {
  run env _AGENT_STORE_LIB=/elsewhere bash -c ". '$REPO_ROOT/.local/lib/runners-hold.sh' && declare -F store_dir _as_real"
  assert_success
}

@test "_as_real resolves a file at the root and a symlinked file (ar-8600)" {
  ln -s "$LIB" "$BATS_TEST_TMPDIR/link.sh"
  run bash -c ". '$LIB' && _as_real /script && echo \"\$_AS_REAL\" && _as_real '$BATS_TEST_TMPDIR/link.sh' && echo \"\$_AS_REAL\""
  assert_success
  assert_line --index 0 "/script"
  assert_line --index 1 "$LIB"
}
