//! `agent-core bins <verb>`: what a checkout builds, the key of its deploy build, and CI's download of
//! that build. The Rust home of the three bash libs dotfiles-autopull sourced; dotfiles-autopull
//! (bash, until its build rounds move here) calls each verb and keeps the pass's own state. A verb that
//! can fail says why as one line on stdout.
//!
//! What to build (plan.rs): `crate-links <checkout> [<rev>]`, `gone-entries <checkout> <rev>`,
//! `bin-crate <checkout> <bin> [<rev>]`, `member-pkgs <checkout> <rev>` (rust_crates lines on stdin),
//! `bin-build-dir <checkout> <root> <bin>`, `installer-tools <checkout>`, `borrow <from> <to>`.
//!
//! The key (key.rs): `build-key <checkout> <rev>` and `deploy-key <checkout> <rev>`, both over the rows of
//! `tests/deploy-key-paths.txt` at <rev>, the one list main-bins.yml reads too.
//!
//! CI's build (ci.rs; reads DOTFILES_AUTOPULL_BUILD_DIR, DOTFILES_AUTOPULL_BUILD_NAMES, DOTFILES_MACHINE_ENV):
//! `ci-have <checkout> <rev> <bin>...` and `ci-install <checkout> <rev> <into> <stamp> <bin>...` exit 1 when
//! CI's build of <rev> is not here, 2 when it lacks a <bin> or does not load, 3 when it could not be put in
//! place; `ci-built`, `ci-running`, `ci-wake-run`, `ci-broke`, `ci-serves`, `compiles-here`; `ci-download` is
//! the part `ci-have` runs under the download lock.
//!
//! `build-named <name>...` (named.rs): dotfiles-autopull --build.

mod ci;
mod decide;
mod key;
mod named;
mod plan;
mod targets;

use super::{print_lines, usage};
use std::io::Read;

/// Everything on stdin.
fn stdin_text() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

/// The first eight characters of a revision, as the bash's `${rev:0:8}`.
fn short(rev: &str) -> &str {
    rev.get(..8).unwrap_or(rev)
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("bins: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    let a = a.as_slice();
    match verb.as_str() {
        "crate-links" => plan::crate_links(a),
        "gone-entries" => plan::gone_entries(a),
        "bin-crate" => plan::bin_crate(a),
        "member-pkgs" => plan::member_pkgs(a),
        "bin-build-dir" => plan::bin_build_dir(a),
        "installer-tools" => plan::installer_tools(a),
        "borrow" => plan::borrow(a),
        "build-key" => key::build_key_verb(a),
        "deploy-key" => key::deploy_key_verb(a),
        "targets" | "crates" | "notes-live" | "unlinked-tools" | "live-paths" => {
            targets::run(verb, a)
        }
        "ci-place" | "ci-hold" => decide::run(verb, a),
        "ci-wake-run" | "ci-download" => ci::run(verb, a),
        "build-named" => named::run(a),
        other => usage(&format!("bins: unknown verb '{other}'")),
    }
}
