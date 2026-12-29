"""The one rule for "a Rust file that is a test module split out of its source file", read by
shape-grow (never indexed for copies) and fact-owners (test text, not code): `src/foo/tests.rs`,
`src/foo/inbox_tests.rs`, `src/foo/tests/x.rs`. A crate's integration tests (`tests/x.rs`, no
`src/` above it) stay code. It is what `significant` in shape-grow cuts off at `#[cfg(test)]`
inside a file, so splitting that module out adds none."""
import re

# An inline module (`mod tests {`, or its `{` on the next line); `mod tests;` is out of line, a file
# of its own, and the code below it is still this file's.
_MOD = re.compile(r'(pub(\([^)]*\))? )?mod \w+\s*(\{|$)')
# The `fixtures` feature is how a crate lends its test helpers to a dependent crate's tests: no shipped build sets it.
CFG_TEST = ('#[cfg(test)]', '#[cfg(any(test, feature = "fixtures"))]')


def heads_test_module(lines, i):
    """Whether `lines[i]` is the `#[cfg(test)]` (or its `fixtures` form) that heads a `mod` at the top level: the module a
    Rust file ends in (attributes, comments and blank lines may sit between the two). A
    `#[cfg(test)]` on a fn, use or const (a test helper among the code) is not it: the code
    below that helper is still the file's code."""
    ln = lines[i]
    cfg = next((c for c in CFG_TEST if ln.startswith(c)), None)
    if cfg is None:
        return False
    rest = ln[len(cfg):].strip()
    if rest:
        return bool(_MOD.match(rest))
    for j in range(i + 1, len(lines)):
        nxt = lines[j].strip()
        if nxt and not nxt.startswith(('#[', '//')):
            return bool(_MOD.match(nxt))
    return False


# A `use` or out-of-line `mod x;` item, after any `pub(...)`: the import lines shape-grow skips.
_IMPORT = re.compile(r'^(pub(\([^)]*\))? )?(use|mod|extern crate)\s')


def heads_import(lines, i):
    """Whether `lines[i]` is an attribute whose item is a `use` or `mod x;` line, which shape-grow skips as an import:
    the attribute goes with it, or a run of `#[cfg(test)]` over out-of-line test modules reads as a copy."""
    if not lines[i].strip().startswith('#['):
        return False
    for j in range(i + 1, len(lines)):
        nxt = lines[j].strip()
        if nxt and not nxt.startswith(('#[', '//')):
            return bool(_IMPORT.match(nxt)) and not _MOD.match(nxt)
    return False


def is_rust_test_file(path):
    parts = path.split('/')
    if not path.endswith('.rs') or 'src' not in parts[:-1]:
        return False
    below = parts[parts.index('src') + 1:]
    below[-1] = below[-1][:-3]
    return any(c.startswith('tests') or c.endswith('_tests') for c in below)
