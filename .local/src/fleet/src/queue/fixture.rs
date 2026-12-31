//! The one queue item builder for this module's tests: `item_file` writes an item as the store
//! holds it, and `world` with `item` and `done` set up a ledger the hold and writer ops read. A
//! test module builds its items here, never with a private writer of its own.

use super::hold::World;
use fleet_base::test_util::{write, Scratch};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A program at `p` that runs `body` under sh.
pub fn script(p: &Path, body: &str) -> String {
    write(p, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

pub fn world(s: &Scratch) -> World {
    let d = &s.0;
    World {
        dir: d.join("q"),
        asks: d.join("asks"),
        hold_bin: script(&d.join("bin/agent-hold"), "case $1 in check) exit 0;; esac"),
        presence: script(&d.join("bin/presence"), "echo here"),
        schedules: script(&d.join("bin/schedules"), "exit 0"),
        cases: script(&d.join("bin/hub-cases"), "exit 1"),
        pr_cache: d.join("pr"),
        pr_ttl: 120,
        desk_start_min: 10,
        prio_words: ["urgent", "high", "normal", "low"]
            .map(String::from)
            .to_vec(),
        now: Some("2026-12-08T12:00".into()),
        glue: script(
            &d.join("bin/glue"),
            "case $2 in pr-state) echo OPEN;; rbw-listing) printf 'listed\\nf\\tk\\n';; *) exit 0;; esac",
        ),
        stale_pr: false,
    }
}

/// A glue whose forge reads PR #2 CLOSED, #3 MERGED, #4 not at all and any other OPEN.
pub fn pr_glue(s: &Scratch) -> String {
    script(
        &s.0.join("bin/glue-forge"),
        "case $3 in *'#2') echo CLOSED;; *'#3') echo MERGED;; *'#4') exit 1;; *) echo OPEN;; esac",
    )
}

/// An item file at `path`: its `slug:` line, the header lines `head` (each ending in a newline),
/// the rule, then `body`.
pub fn item_file(path: &Path, slug: &str, head: &str, body: &str) -> PathBuf {
    write(path, &format!("slug: {slug}\n{head}---\n{body}\n"));
    path.to_path_buf()
}

/// An item in `state` of the world's ledger; its path.
pub fn item(w: &World, state: &str, slug: &str, head: &str) -> String {
    let f = w.dir.join(state).join(format!("1-{slug}.md"));
    item_file(&f, slug, head, "brief").display().to_string()
}

/// A done item closed with `status`, its other header lines `head`.
pub fn done(w: &World, slug: &str, status: &str, head: &str) {
    write(
        &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
        &format!("slug: {slug}\nstatus: {status}\n{head}finished: 2026-12-01T00:00:00Z\n---\n"),
    );
}
