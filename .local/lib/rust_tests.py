"""The one rule for "a Rust file that is a test module split out of its source file", read by
shape-grow (never indexed for copies) and fact-owners (test text, not code): `src/foo/tests.rs`,
`src/foo/inbox_tests.rs`, `src/foo/tests/x.rs`. A crate's integration tests (`tests/x.rs`, no
`src/` above it) stay code. It is what `significant` in shape-grow cuts off at `#[cfg(test)]`
inside a file, so splitting that module out adds none."""


def is_rust_test_file(path):
    parts = path.split('/')
    if not path.endswith('.rs') or 'src' not in parts[:-1]:
        return False
    below = parts[parts.index('src') + 1:]
    below[-1] = below[-1][:-3]
    return any(c.startswith('tests') or c.endswith('_tests') for c in below)
