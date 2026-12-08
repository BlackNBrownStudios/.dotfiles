use super::*;
use std::fs;

/// A scratch git repo at a fresh temp dir named by `tag`.
fn repo(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("notes-history-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    run_git(&root, &["init", "-q"]);
    root
}

fn run_git(root: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// Commit the whole tree as `host` would, at `at` (an RFC 3339 time).
fn sync(root: &Path, host: &str, at: &str) {
    run_git(root, &["add", "-A"]);
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args([
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("{host} store-sync now"),
        ])
        .env("GIT_AUTHOR_DATE", at)
        .env("GIT_COMMITTER_DATE", at)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

fn write(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn stages(changes: &[Change]) -> Vec<(&str, &str)> {
    changes
        .iter()
        .map(|c| (c.name.as_str(), c.stage.as_str()))
        .collect()
}

#[test]
fn a_rows_line_reads_as_its_stages_in_the_flows_words() {
    let row = |mark: &str, marker: &str| {
        format!("- [{mark}] feat(x): y #size/s <!-- id:nc-9 {marker}-->")
    };
    assert_eq!(row_stage(&row(" ", "filed:2026-12-01 ")), "backlog");
    assert_eq!(row_stage(&row("/", "filed:2026-12-01 ")), "queued");
    assert_eq!(
        row_stage(&row("/", "filed:2026-12-01 run:1201 ")),
        "running"
    );
    assert_eq!(row_stage(&row("x", "done:2026-12-02 pr:o/r#1 ")), "done");
    assert_eq!(row_stage(&row("x", "dropped: dup ")), "dropped");
}

#[test]
fn the_sheets_history_gives_each_stage_once_and_ignores_another_row() {
    let vault = repo("board");
    let scope = vault.join("lab/projects");
    let sheet = scope.join("current/nc/agent/README.md");
    let other = "- [ ] fix(x): other <!-- id:nc-90 filed:2026-12-01 -->\n";
    let line = |mark: &str, extra: &str| {
        format!("- [{mark}] feat(x): y <!-- id:nc-9 filed:2026-12-01{extra} -->\n")
    };
    write(&sheet, &format!("# nc\n{other}{}", line(" ", "")));
    sync(&vault, "razer-laptop", "2026-12-01T10:00:00-08:00");
    // A tag edit keeps the stage: no change. Then a move to another section.
    write(
        &sheet,
        &format!(
            "# nc\n{other}{}",
            line(" ", "").replace(" <!--", " #go <!--")
        ),
    );
    sync(&vault, "razer-laptop", "2026-12-01T10:05:00-08:00");
    write(&sheet, &format!("# nc\n{}{other}", line("/", "")));
    sync(&vault, "razer-laptop", "2026-12-01T11:00:00-08:00");
    write(&sheet, &format!("# nc\n{}{other}", line("/", " run:1201")));
    sync(&vault, "hp-victus", "2026-12-01T11:10:00-08:00");
    write(
        &sheet,
        &format!("# nc\n{other}{}", line("x", " done:2026-12-01")),
    );
    sync(&vault, "razer-laptop", "2026-12-01T12:00:00-08:00");
    write(&sheet, &format!("# nc\n{other}"));
    sync(&vault, "razer-laptop", "2026-12-02T09:00:00-08:00");
    let changes = board_changes(&vault, &scope, "nc-9");
    let mut sorted = changes;
    sort(&mut sorted);
    assert_eq!(
        stages(&sorted),
        [
            ("nc-9", "backlog"),
            ("nc-9", "queued"),
            ("nc-9", "running"),
            ("nc-9", "done"),
            ("nc-9", "gone")
        ]
    );
    assert_eq!(sorted[2].host, "hp-victus");
    assert_eq!(sorted[0].source, "board");
    assert!(board_changes(&vault, &scope, "nc-1").is_empty());
    let _ = fs::remove_dir_all(&vault);
}

#[test]
fn the_stores_history_follows_the_rows_items_through_the_queue_dirs() {
    let store = repo("queue");
    let q = store.join("queue");
    // The row's own slug, and a plan phase that names the row in its from: line.
    let a = "20261201-100000-nc-9.md";
    let b = "20261201-120000-plan-p2.md";
    let item = |status: &str| format!("slug: nc-9\nfrom: board:nc:nc-9\n{status}---\nbody\n");
    let phase = "slug: plan-p2\nfrom: board:nc:nc-9\n---\nbody\n";
    // An item of another row must not show.
    write(
        &q.join("queued/20261201-100000-nc-90.md"),
        "slug: nc-90\nfrom: board:nc:nc-90\n---\n",
    );
    write(&q.join("queued").join(a), &item(""));
    sync(&store, "razer-laptop", "2026-12-01T10:00:30-08:00");
    fs::rename(q.join("queued").join(a), {
        fs::create_dir_all(q.join("running")).unwrap();
        q.join("running").join(a)
    })
    .unwrap();
    sync(&store, "cachyos-x8664-main", "2026-12-01T10:02:00-08:00");
    write(&q.join("running").join(a), &item("session: s1\n"));
    sync(&store, "razer-laptop", "2026-12-01T10:03:00-08:00");
    fs::remove_file(q.join("running").join(a)).unwrap();
    write(&q.join("done/2026-12-01").join(a), &item("status: ok\n"));
    write(&q.join("queued").join(b), phase);
    // A hand session's item names the row in row:, a phase that closes it in takes:.
    write(
        &q.join("running/20261201-120100-hand.md"),
        "slug: hand\nrow: nc:nc-9\n---\n",
    );
    write(
        &q.join("queued/20261201-120200-other-p1.md"),
        "slug: other-p1\ntakes: nc-90,nc-9\n---\n",
    );
    write(
        &q.join("queued/20261201-120300-near.md"),
        "slug: near\ntakes: nc-91, nc-90\n---\n",
    );
    sync(&store, "razer-laptop", "2026-12-01T12:00:30-08:00");
    let mut changes = queue_changes(&store, "nc-9");
    sort(&mut changes);
    assert_eq!(
        stages(&changes),
        [
            ("nc-9", "queued"),
            ("nc-9", "running"),
            ("hand", "running"),
            ("nc-9", "done:ok"),
            ("other-p1", "queued"),
            ("plan-p2", "queued")
        ]
    );
    assert_eq!(changes[1].host, "cachyos-x8664-main");
    assert!(changes.iter().all(|c| c.source == "queue"));
    // An item slug alone reads the same file's moves.
    assert_eq!(queue_changes(&store, "plan-p2").len(), 1);
    let _ = fs::remove_dir_all(&store);
}

#[test]
fn an_item_path_parts_and_a_subjects_host() {
    assert_eq!(
        item_of("queue/done/2026-12-01/20261201-100000-ar-215-p2.md"),
        Some(("20261201-100000-ar-215-p2", "ar-215-p2"))
    );
    assert_eq!(item_of("queue/headerless.log"), None);
    assert_eq!(item_of("queue/admission.md"), None);
    assert_eq!(queue_state("queue/done/2026-12-01/x.md"), Some("done"));
    assert_eq!(
        head_fields("abc\x1f2026-12-01T10:00:00-08:00\x1fhp-victus store-sync all"),
        Some(("abc", "2026-12-01T10:00:00-08:00", "hp-victus"))
    );
    assert_eq!(
        head_fields("abc\x1f2026-12-01T10:00:00-08:00\x1fmerge stuff").map(|h| h.2),
        Some("-")
    );
    assert_eq!(regex_escape("a.b"), "a\\.b");
}
