//! The one queue item builder for this module's tests: `item_file` writes an item as the store
//! holds it, and `world` with `item` and `done` set up a ledger the hold and writer ops read. A
//! test module builds its items here, never with a private writer of its own.

use super::{hold::World, owners::Item};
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

/// The on-disk item text; `head` ends in a newline and `body` keeps its exact bytes.
pub fn text(head: &str, body: &str) -> String {
    format!("{head}---\n{body}")
}

/// An in-memory item with only its slug and state set.
pub fn owned(slug: &str, state: &str) -> Item {
    Item {
        slug: slug.into(),
        state: state.into(),
        ..Item::default()
    }
}

/// A parsed item with the supplied header and body.
pub fn parsed(state: &str, head: &str, body: &str) -> Item {
    Item::parse(state, &text(head, body)).unwrap()
}

/// An item file at `path`; `head` ends in a newline and `body` keeps its exact bytes.
pub fn item_file(path: &Path, slug: &str, head: &str, body: &str) -> PathBuf {
    write(path, &text(&format!("slug: {slug}\n{head}"), body));
    path.to_path_buf()
}

/// An item in `state` of the world's ledger; its path.
pub fn item(w: &World, state: &str, slug: &str, head: &str) -> String {
    let f = w.dir.join(state).join(format!("1-{slug}.md"));
    item_file(&f, slug, head, "brief\n").display().to_string()
}

/// A done item closed with `status`, its other header lines `head`.
pub fn done(w: &World, slug: &str, status: &str, head: &str) {
    item_file(
        &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
        slug,
        &format!("status: {status}\n{head}finished: 2026-12-01T00:00:00Z\n"),
        "",
    );
}

/// A JSON queue item; `extra` is a comma-prefixed sequence of JSON fields.
pub fn json_item(slug: &str, state: &str, extra: &str) -> fleet_base::json::Value {
    fleet_base::json::parse(&format!(
        r#"{{"slug":{},"state":{}{extra}}}"#,
        fleet_base::json::quote(slug),
        fleet_base::json::quote(state),
    ))
    .unwrap()
}

/// A landing estimate sample, with `took` measured from `queued`.
pub fn landing_item(queued: i64, took: Option<i64>, landed: bool) -> super::landing::Item {
    super::landing::Item {
        project: "p".into(),
        queued,
        finished: took.map(|t| queued + t),
        landed,
    }
}

#[test]
fn file_fixture_preserves_duplicate_headers_and_body_newlines() {
    let s = Scratch::new("queue-item-fixture");
    let path = item_file(
        &s.0.join("queued/a.md"),
        "a",
        "status: failed\nstatus: ok\n",
        "line one\n---\nline two\n\n",
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "slug: a\nstatus: failed\nstatus: ok\n---\nline one\n---\nline two\n\n"
    );
    assert_eq!(text("slug: a\n", ""), "slug: a\n---\n");
}
