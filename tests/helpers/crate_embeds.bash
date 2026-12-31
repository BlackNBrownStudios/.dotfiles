# shellcheck shell=bash
# crate_embeds <crate>: each file that <crate> (a path from the repo root) or a path dependency of it, at any depth,
# reads at build time, one a line, sorted, as a path from the root. Read at build time is the literal path of an
# include_str! or include_bytes!, resolved from its source file as rustc does, or a literal "../" path in a build.rs
# naming a file, resolved from the crate (fleet's board-keys.sh). A path built by concat! or env! is not seen.
# Callers: unit/ci_bin_keys.bats (the binary cache keys), unit/ci_gate.bats (the real-notes pins).
crate_embeds() {
  python3 -I - "$1" "$(cd "$BATS_TEST_DIRNAME/../.." && pwd)" <<'PY'
import os, re, sys
crate, root = sys.argv[1:]
crates, todo = [], [crate]
while todo:
    c = os.path.normpath(todo.pop())
    if c in crates:
        continue
    crates.append(c)
    text = re.sub(r"#.*", "", open(os.path.join(root, c, "Cargo.toml")).read())
    todo += [d for p in re.findall(r'path *= *"([^"]*)"', text)
             if os.path.isfile(os.path.join(root, d := os.path.join(c, p), "Cargo.toml"))]
embeds = set()
for c in crates:
    for d, subs, files in os.walk(os.path.join(root, c)):
        subs[:] = [s for s in subs if s != "target"]
        for f in (f for f in files if f.endswith(".rs")):
            for p in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]*)"', open(os.path.join(d, f)).read()):
                embeds.add(os.path.relpath(os.path.normpath(os.path.join(d, p)), root))
    build = os.path.join(root, c, "build.rs")
    if os.path.isfile(build):
        for p in re.findall(r'"(\.\./[^"]*)"', open(build).read()):
            if os.path.isfile(f := os.path.normpath(os.path.join(root, c, p))):
                embeds.add(os.path.relpath(f, root))
for e in sorted(embeds):
    print(e)
PY
}
