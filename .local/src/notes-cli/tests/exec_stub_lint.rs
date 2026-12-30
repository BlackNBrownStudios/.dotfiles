//! A test that writes an executable stub and sets its mode by hand races another test's fork
//! (ETXTBSY, seen on #6257). Every stub goes through `exec_stub::write_exec`, which waits that out.

use std::fs;
use std::path::{Path, PathBuf};

/// The one file that sets an exec mode.
const HELPER: &str = "tests/support/exec_stub.rs";

/// Every `.rs` file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn only_the_exec_stub_helper_sets_an_exec_mode() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Split, so this file does not match itself.
    let needle = concat!("from_mode", "(0o7");
    let mut files = Vec::new();
    for dir in ["src", "tests"] {
        rust_files(&root.join(dir), &mut files);
    }
    let mut hits = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap();
        if rel == Path::new(HELPER) {
            continue;
        }
        for (i, line) in fs::read_to_string(f).unwrap().lines().enumerate() {
            if line.contains(needle) {
                hits.push(format!("{}:{}: {}", rel.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "write an executable stub with exec_stub::write_exec ({HELPER}), which waits out ETXTBSY, not by hand:\n{}",
        hits.join("\n")
    );
}
