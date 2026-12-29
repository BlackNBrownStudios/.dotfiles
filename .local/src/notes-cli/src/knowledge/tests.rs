use super::*;

fn vault(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notes-knowledge-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("knowledge")).unwrap();
    dir
}

fn profile(root: &Path) -> Profile {
    config::test_profile(root.to_str().unwrap())
}

fn logger(root: &Path) -> Logger {
    Logger::new(root.join(".state/journal.log"), false)
}

#[test]
fn trace_says_where_a_moved_or_merged_page_is_now() {
    // ar-3783: a log from before a move names the old page, and the log is never rewritten.
    let root = vault("trace-moved");
    fs::create_dir_all(root.join("knowledge/subjects/health")).unwrap();
    fs::write(root.join("knowledge/subjects/health/bw.md"), "# BW\n").unwrap();
    fs::write(root.join("knowledge/live.md"), "# Live\n").unwrap();
    let moves = HashMap::from([
        (
            "knowledge/health/bw.md".to_string(),
            ("knowledge/subjects/health/bw.md".to_string(), false),
        ),
        (
            "knowledge/old/day.md".to_string(),
            ("knowledge/live.md".to_string(), true),
        ),
    ]);
    let line = "- `s1` journal/refs/x.md: compiled into [[knowledge/health/bw]], [[knowledge/old/day|Day]], [[knowledge/live]], [[knowledge/lost]]";
    assert_eq!(
            moved_note(line, &moves, &root),
            format!("{line} ([[knowledge/health/bw]] now [[knowledge/subjects/health/bw]]; [[knowledge/old/day]] merged into [[knowledge/live]]; [[knowledge/lost]] is gone, and no recorded move names it)")
        );
    let plain = "- `s2` journal/refs/y.md: compiled into [[knowledge/live]]";
    assert_eq!(moved_note(plain, &moves, &root), plain);
    // a trace of the page where it is now also finds the logs that name its old path
    assert_eq!(
        earlier_names(&moves, "knowledge/subjects/health/bw"),
        ["knowledge/health/bw"]
    );
    assert!(earlier_names(&moves, "knowledge/health/bw").is_empty());
}

fn article(title: &str, body: &str) -> String {
    format!(
            "---\ntitle: {title}\nsummary: what {title} is\ntags: [software, reference]\nupdated: 2026-10-13\nsources: [journal/daily/2026-10-13.md]\n---\n\n# {title}\n\n{body}\n"
        )
}

fn batch(root: &Path, json: &str) -> PathBuf {
    let f = root.join("ops.json");
    fs::write(&f, json).unwrap();
    f
}

fn op(kind: &str, path: &str, content: &str) -> String {
    format!(
        r#"{{"op":"{kind}","path":"{path}","content":{},"reason":"r","sources":["s1"]}}"#,
        serde_json_string(content)
    )
}

fn serde_json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

fn run(root: &Path, ops: &[String]) -> Result<Outcome> {
    let json = format!(
        r#"{{"date":"2026-10-13","sources":[{{"id":"s1","path":"journal/daily/2026-10-13.md","excerpt":"a fact"}}],"ops":[{}]}}"#,
        ops.join(",")
    );
    let f = batch(root, &json);
    apply(
        &profile(root),
        &logger(root),
        &f,
        None,
        false,
        None,
        &List::default(),
    )
}

#[test]
fn a_null_optional_field_reads_as_absent_not_as_a_refused_batch() {
    let root = vault("null-field");
    let f = batch(
        &root,
        &format!(
            r#"{{"date":"2026-10-13","sources":[{{"id":"s1","path":"journal/daily/2026-10-13.md","excerpt":null,"why":null}}],"ops":[{{"op":"create","path":"knowledge/software/gw.md","content":{},"reason":null,"sources":["s1"],"aliases":null,"dropped":null}}]}}"#,
            serde_json_string(&article("gw", "body"))
        ),
    );
    let out = apply(
        &profile(&root),
        &logger(&root),
        &f,
        None,
        false,
        None,
        &List::default(),
    )
    .unwrap();
    assert_eq!(out.created, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn create_writes_the_article_and_the_log() {
    let root = vault("create");
    let out = run(
        &root,
        &[op(
            "create",
            "knowledge/software/gw.md",
            &article("gw", "body"),
        )],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 0));
    assert!(root.join("knowledge/software/gw.md").exists());
    let log = fs::read_to_string(root.join("knowledge/_log/2026/10/2026-10-13.md")).unwrap();
    assert!(
        log.contains("- created [[knowledge/software/gw]]: r (s1)"),
        "{log}"
    );
    assert!(
        log.contains("### s1: [[journal/daily/2026-10-13]]\n> a fact"),
        "{log}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_op_that_adds_a_live_line_about_a_retired_host_is_rejected_and_one_that_says_sold_is_not() {
    let root = vault("retired");
    let gone =
        crate::knowledge_retired::parse("host\tmac-studio\tleft the home-config inventory\n")
            .unwrap();
    let day = |d: &str, ops: &[String]| {
        let f = batch(
            &root,
            &format!(
                r#"{{"date":"{d}","sources":[{{"id":"s1","path":"journal/daily/2026-10-13.md"}}],"ops":[{}]}}"#,
                ops.join(",")
            ),
        );
        apply(
            &profile(&root),
            &logger(&root),
            &f,
            None,
            false,
            None,
            &gone,
        )
        .unwrap()
    };
    let live = op(
        "create",
        "knowledge/software/llm.md",
        &article("llm", "MLX runs on the Mac Studio."),
    );
    let out = day("2026-10-13", std::slice::from_ref(&live));
    assert_eq!((out.created, out.rejected), (0, 1));
    let log = fs::read_to_string(root.join("knowledge/_log/2026/10/2026-10-13.md")).unwrap();
    assert!(
        log.contains("line 11 names `mac-studio` as live, but it left the home-config inventory"),
        "{log}"
    );
    // Negative control: the same page saying the host was sold applies.
    let sold = op(
        "create",
        "knowledge/software/llm.md",
        &article("llm", "MLX ran on the Mac Studio until it was sold."),
    );
    assert_eq!(day("2026-10-14", &[sold]).created, 1);
    // A stale line already on the page does not block an update that leaves it alone.
    fs::write(
        root.join("knowledge/software/llm.md"),
        article("llm", "MLX runs on the Mac Studio."),
    )
    .unwrap();
    let more = op(
        "update",
        "knowledge/software/llm.md",
        &article("llm", "MLX runs on the Mac Studio.\nA new fact."),
    );
    assert_eq!(day("2026-10-15", &[more]).updated, 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_date_is_applied_once() {
    let root = vault("once");
    run(&root, &[]).unwrap();
    let err = run(&root, &[]).unwrap_err().to_string();
    assert!(err.contains("already exists"), "{err}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn writes_outside_the_articles_are_rejected() {
    let root = vault("paths");
    let a = article("x", "b");
    let out = run(
        &root,
        &[
            op("create", "knowledge/../journal/x.md", &a),
            op("create", "journal/daily/x.md", &a),
            op("create", "knowledge/_log/2026/10/x.md", &a),
            op("create", "knowledge/SCHEMA.md", &a),
            op("create", "knowledge/README.md", &a),
            op("create", "knowledge/x.txt", &a),
            op("create", "/etc/x.md", &a),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (0, 7));
    assert!(rejections(&out).contains("the README is generated"));
    assert!(!root.join("journal").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn frontmatter_is_required() {
    let root = vault("fm");
    let out = run(
        &root,
        &[
            op("create", "knowledge/a.md", "# no frontmatter\n"),
            op("create", "knowledge/b.md", "---\ntitle: b\n---\n# b\n"),
        ],
    )
    .unwrap();
    assert_eq!(out.rejected, 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn create_and_update_must_match_the_file() {
    let root = vault("verbs");
    fs::write(root.join("knowledge/old.md"), article("old", "b")).unwrap();
    let out = run(
        &root,
        &[
            op("create", "knowledge/old.md", &article("old", "b2")),
            op("update", "knowledge/new.md", &article("new", "b")),
        ],
    )
    .unwrap();
    assert_eq!(out.rejected, 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_update_may_not_gut_an_article_without_a_reason() {
    let root = vault("shrink");
    let long = article("big", &"a sentence worth keeping. ".repeat(40));
    fs::write(root.join("knowledge/big.md"), &long).unwrap();
    let out = run(
        &root,
        &[op("update", "knowledge/big.md", &article("big", "x"))],
    )
    .unwrap();
    assert_eq!(out.rejected, 1);
    assert_eq!(
        fs::read_to_string(root.join("knowledge/big.md")).unwrap(),
        long
    );
    let _ = fs::remove_dir_all(&root);
}

/// Twenty facts, one per line: `flag-N` spans and `#1NN` refs.
fn fact_lines(n: std::ops::Range<usize>) -> String {
    n.map(|i| format!("- `flag-{i}` shipped in #1{i:02}\n"))
        .collect()
}

#[test]
fn an_update_that_drops_facts_unsaid_is_refused_and_names_them() {
    let root = vault("facts-lost");
    let old = article("ci", &fact_lines(10..20));
    fs::write(root.join("knowledge/ci.md"), &old).unwrap();
    // Same size or bigger: the byte share alone would let it through.
    let new = article(
        "ci",
        &format!("{}{}", fact_lines(10..14), "plain words. ".repeat(40)),
    );
    let out = run(&root, &[op("update", "knowledge/ci.md", &new)]).unwrap();
    assert_eq!((out.updated, out.rejected), (0, 1));
    assert_eq!(
        fs::read_to_string(root.join("knowledge/ci.md")).unwrap(),
        old
    );
    let log = fs::read_to_string(out.log).unwrap();
    assert!(log.contains("drops 12 of 20 facts unsaid: `#114`"), "{log}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_update_may_drop_the_lines_it_quotes_with_a_why_and_the_log_keeps_them() {
    let root = vault("facts-dropped");
    let old = article("ci", &fact_lines(10..20));
    fs::write(root.join("knowledge/ci.md"), &old).unwrap();
    let new = article("ci", &fact_lines(10..14));
    let gone = fact_lines(14..20);
    let with = |text: &str, why: &str| {
        let base = op("update", "knowledge/ci.md", &new);
        format!(
            r#"{},"dropped":[{{"text":{},"why":"{why}"}}]}}"#,
            base.strip_suffix('}').unwrap(),
            serde_json_string(text)
        )
    };
    // NEGATIVE CONTROLS: no why, and a quote that is not the old page's text
    for bad in [with(&gone, ""), with("- `flag-14` and others", "retired")] {
        let out = run(&root, &[bad]).unwrap();
        assert_eq!(out.rejected, 1);
        fs::remove_dir_all(root.join("knowledge/_log")).unwrap(); // the date was applied once
    }
    let out = run(&root, &[with(&gone, "the lane was retired")]).unwrap();
    assert_eq!((out.updated, out.rejected), (1, 0));
    let log = fs::read_to_string(out.log).unwrap();
    assert!(
        log.contains("  - dropped old lines 15-20: the lane was retired\n"),
        "{log}"
    );
    assert!(
        !log.contains("flag-14"),
        "removed text is not copied: {log}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_split_keeps_its_facts_only_when_the_other_page_is_written() {
    let root = vault("facts-split");
    let old = article("ci", &fact_lines(10..20));
    fs::write(root.join("knowledge/ci.md"), &old).unwrap();
    let kept = op(
        "update",
        "knowledge/ci.md",
        &article("ci", &fact_lines(10..14)),
    );
    let moved = article("lanes", &fact_lines(14..20));
    let bad = moved.replace("tags: [software, reference]", "tags: [no-such-tag]");
    let out = run(
        &root,
        &[
            kept.clone(),
            op("create", "knowledge/software/lanes.md", &bad),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.updated, out.rejected), (0, 0, 2));
    assert_eq!(
        fs::read_to_string(root.join("knowledge/ci.md")).unwrap(),
        old
    );
    fs::remove_dir_all(root.join("knowledge/_log")).unwrap(); // the date was applied once
    let out = run(
        &root,
        &[kept, op("create", "knowledge/software/lanes.md", &moved)],
    )
    .unwrap();
    assert_eq!((out.created, out.updated, out.rejected), (1, 1, 0));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_small_loss_applies_with_a_warning() {
    let root = vault("facts-few");
    fs::write(
        root.join("knowledge/ci.md"),
        article("ci", &fact_lines(10..20)),
    )
    .unwrap();
    let new = article("ci", &fact_lines(10..19));
    let out = run(&root, &[op("update", "knowledge/ci.md", &new)]).unwrap();
    assert_eq!((out.updated, out.rejected), (1, 0));
    let log = fs::read_to_string(out.log).unwrap();
    assert!(
        log.contains("drops 2 of 20 facts unsaid: `#119`, `flag-19`"),
        "{log}"
    );
    let _ = fs::remove_dir_all(&root);
}

/// One update of `old` to `new`, and maybe a second op, on a fresh vault: (updated, rejected, log).
fn update(name: &str, old: &str, new: &str, more: &[String]) -> (usize, usize, String) {
    let root = vault(name);
    fs::write(root.join("knowledge/ci.md"), article("ci", old)).unwrap();
    fs::write(
        root.join("knowledge/other.md"),
        article("other", "has #114"),
    )
    .unwrap();
    let mut ops = vec![op("update", "knowledge/ci.md", &article("ci", new))];
    ops.extend_from_slice(more);
    let out = run(&root, &ops).unwrap();
    let log = fs::read_to_string(&out.log).unwrap();
    let _ = fs::remove_dir_all(&root);
    (out.updated, out.rejected, log)
}

#[test]
fn a_page_cut_to_a_line_is_refused_however_few_facts_it_had() {
    let prose = "words that say how it works and why\n".repeat(40);
    let old = format!("{}{prose}", fact_lines(10..15));
    let (updated, rejected, log) = update("facts-gut", &old, "- `flag-10`", &[]);
    assert_eq!((updated, rejected), (0, 1), "{log}");
    assert!(log.contains("shrinks the article"), "{log}");
    // Shorter prose that keeps every fact is an edit, not a loss.
    assert_eq!(update("facts-tight", &old, &fact_lines(10..15), &[]).0, 1);
}

#[test]
fn every_kind_of_fact_is_missed_when_it_goes() {
    let keep = fact_lines(10..60);
    for (i, (gone, name)) in [
        ("```sh\nsystemctl restart web\n```", "systemctl restart web"),
        (
            "run `a-command --with a-flag --that-is longer-than-sixty-characters --by far`",
            "a-command --with a-flag ...",
        ),
        ("pin v0.5.3", "v0.5.3"),
        ("export GH_TOKEN", "GH_TOKEN"),
        ("on EC2", "EC2"),
        ("## Sources\n\n- s\n\n## Notes\n\nport 8080", "8080"),
        ("## Sources of delay\n\nport 8080", "8080"),
    ]
    .into_iter()
    .enumerate()
    {
        let old = format!("{keep}\n{gone}\n");
        let (_, _, log) = update(&format!("facts-kind-{i}"), &old, &keep, &[]);
        assert!(
            log.contains(&format!("facts unsaid: `{name}`")),
            "{gone}: {log}"
        );
    }
    // A source line and a generated repo doc link are not the page's facts.
    let old = format!("{keep}\n## Repo docs\n\n- [[.repos/a/v1.2|A]]\n\n## Sources\n\n- at 8080\n");
    let log = update("facts-not", &old, &keep, &[]).2;
    assert!(!log.contains("unsaid"), "{log}");
}

#[test]
fn a_longer_number_or_name_does_not_keep_the_old_one() {
    let old = (10..20)
        .map(|i| format!("- `flag-{i}` took {i}0 s\n"))
        .collect::<String>();
    let new = (10..20)
        .map(|i| format!("- `flag-{i}-b` took {i}00 s\n"))
        .collect::<String>();
    assert_eq!(update("facts-prefix", &old, &new, &[]).1, 1);
    // The same facts with other punctuation around them are kept.
    let new = (10..20)
        .map(|i| format!("(flag-{i}, {i}0). "))
        .collect::<String>();
    let log = update("facts-punct", &old, &new, &[]).2;
    assert!(!log.contains("unsaid"), "{log}");
}

#[test]
fn a_page_that_already_held_a_fact_is_not_its_new_home() {
    let (old, new) = (
        fact_lines(10..60),
        fact_lines(10..60).replace(" shipped in #114", ""),
    );
    let other = |body: &str| [op("update", "knowledge/other.md", &article("other", body))];
    let log = update("facts-held", &old, &new, &other("still has #114")).2;
    assert!(log.contains("1 of 100 facts unsaid: `#114`"), "{log}");
    let old = old.replace("#114", "#914");
    let log = update("facts-moved", &old, &new, &other("has #114, gains #914")).2;
    assert!(!log.contains("unsaid"), "{log}");
}

#[test]
fn an_update_never_moves_updated_or_reviewed_back() {
    let root = vault("aging");
    let now = article("a", "kept").replace("updated: 2026-10-13", "updated: 2026-11-01");
    fs::write(root.join("knowledge/a.md"), &now).unwrap();
    let older = article("a", "kept, and one more fact");
    let out = run(&root, &[op("update", "knowledge/a.md", &older)]).unwrap();
    assert_eq!(out.rejected, 1);
    assert_eq!(
        fs::read_to_string(root.join("knowledge/a.md")).unwrap(),
        now
    );
    fs::remove_dir_all(root.join("knowledge/_log")).unwrap(); // the date was applied once
    let same = older.replace("updated: 2026-10-13", "updated: 2026-11-01");
    let out = run(&root, &[op("update", "knowledge/a.md", &same)]).unwrap();
    assert_eq!(out.rejected, 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_update_loses_to_a_human_edit_made_during_the_run() {
    let root = vault("race");
    fs::write(root.join("knowledge/a.md"), article("a", "human")).unwrap();
    let f = batch(
        &root,
        &format!(
            r#"{{"date":"2026-10-13","ops":[{}]}}"#,
            op("update", "knowledge/a.md", &article("a", "engine"))
        ),
    );
    // The engine started a minute before the human's save.
    let started = mtime_secs(&root.join("knowledge/a.md")).unwrap() - 60;
    let out = apply(
        &profile(&root),
        &logger(&root),
        &f,
        Some(started),
        false,
        None,
        &List::default(),
    )
    .unwrap();
    assert_eq!(out.rejected, 1);
    assert!(fs::read_to_string(root.join("knowledge/a.md"))
        .unwrap()
        .contains("human"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_hand_written_article_is_snapshotted_once() {
    let root = vault("orig");
    fs::write(root.join("knowledge/mine.md"), "# mine\n\nhand written\n").unwrap();
    run(
        &root,
        &[op(
            "update",
            "knowledge/mine.md",
            &article("mine", "hand written, compiled"),
        )],
    )
    .unwrap();
    let copy = root.join("knowledge/_log/originals/mine.md");
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "# mine\n\nhand written\n"
    );

    // The second rewrite is of an engine article (it now has `sources:`): no new copy.
    fs::remove_file(&copy).unwrap();
    let f = batch(
        &root,
        &format!(
            r#"{{"date":"2026-10-14","ops":[{}]}}"#,
            op(
                "update",
                "knowledge/mine.md",
                &article("mine", "hand written, compiled again")
            )
        ),
    );
    apply(
        &profile(&root),
        &logger(&root),
        &f,
        None,
        false,
        None,
        &List::default(),
    )
    .unwrap();
    assert!(!copy.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn too_many_ops_refuses_the_whole_batch() {
    let root = vault("cap");
    let ops: Vec<String> = (0..=MAX_OPS)
        .map(|i| op("create", &format!("knowledge/n{i}.md"), &article("n", "b")))
        .collect();
    assert!(run(&root, &ops).is_err());
    assert!(!root.join("knowledge/_log").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dry_run_writes_nothing() {
    let root = vault("dry");
    let json = format!(
        r#"{{"date":"2026-10-13","ops":[{}]}}"#,
        op("create", "knowledge/a.md", &article("a", "b"))
    );
    let f = batch(&root, &json);
    let out = apply(
        &profile(&root),
        &logger(&root),
        &f,
        None,
        true,
        None,
        &List::default(),
    )
    .unwrap();
    assert_eq!(out.created, 1);
    assert!(!root.join("knowledge/a.md").exists());
    assert!(!out.log.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn due_puts_never_reviewed_first_and_skips_logs_and_schema() {
    let root = vault("due");
    let k = root.join("knowledge");
    fs::write(k.join("SCHEMA.md"), SCHEMA_TEMPLATE).unwrap();
    fs::create_dir_all(k.join("_log/2026/10")).unwrap();
    fs::write(k.join("_log/2026/10/2026-10-13.md"), "x").unwrap();
    fs::write(
        k.join("old.md"),
        "---\ntitle: o\nreviewed: 2026-01-01\n---\n",
    )
    .unwrap();
    fs::write(
        k.join("new.md"),
        "---\ntitle: n\nreviewed: 2026-10-01\n---\n",
    )
    .unwrap();
    fs::write(k.join("never.md"), "# never\n").unwrap();
    assert_eq!(
        due(&profile(&root), 5).unwrap(),
        vec!["knowledge/never.md", "knowledge/old.md", "knowledge/new.md"]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn due_lists_oversize_pages_first_core_then_largest_with_their_size() {
    use crate::knowledge_read::PAGE_MAX;
    let root = vault("due-oversize");
    let k = root.join("knowledge");
    fs::write(
        k.join("domains.toml"),
        "[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\n\n[[domain]]\nid = \"subjects/x\"\nis = \"x\"\n",
    )
    .unwrap();
    for d in ["core/ops", "subjects/x"] {
        fs::create_dir_all(k.join(d)).unwrap();
    }
    let page = |reviewed: &str, extra: usize| {
        let head = format!("---\ntitle: t\nreviewed: {reviewed}\n---\n");
        format!("{head}{}", "z".repeat(PAGE_MAX + extra - head.len()))
    };
    // Never reviewed, but under the limit: it waits behind every oversize page.
    fs::write(k.join("never.md"), "# never\n").unwrap();
    // Exactly at the limit is not oversize (negative control).
    fs::write(k.join("subjects/x/at.md"), page("2026-01-01", 0)).unwrap();
    fs::write(k.join("subjects/x/big.md"), page("2026-01-01", 900)).unwrap();
    fs::write(k.join("core/ops/small.md"), page("2026-10-01", 1)).unwrap();
    fs::write(k.join("core/ops/large.md"), page("2026-10-01", 500)).unwrap();
    let got = due(&profile(&root), 5).unwrap();
    let paths: Vec<&str> = got.iter().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(
        paths,
        vec![
            "knowledge/core/ops/large.md",
            "knowledge/core/ops/small.md",
            "knowledge/subjects/x/big.md",
            "knowledge/never.md",
            "knowledge/subjects/x/at.md",
        ]
    );
    assert_eq!(
        got[0],
        format!(
            "knowledge/core/ops/large.md ({} bytes, over the {PAGE_MAX}-byte page limit)",
            PAGE_MAX + 500
        )
    );
    assert_eq!(got[3], "knowledge/never.md");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_unknown_tag_is_refused() {
    let root = vault("tags");
    let a = article("a", "b").replace("[software, reference]", "[software, madeup]");
    let out = run(
        &root,
        &[
            op("create", "knowledge/a.md", &a),
            // Negative control: the same op with schema tags applies.
            op("create", "knowledge/b.md", &article("b", "b")),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 1));
    assert!(!root.join("knowledge/a.md").exists());
    let log = fs::read_to_string(&out.log).unwrap();
    assert!(log.contains("tag `madeup` is not in the schema"), "{log}");
    let _ = fs::remove_dir_all(&root);
}

const REGISTRY: &str = "[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\ncanonical = [\"LSD/release.md\"]\n\n[[domain]]\nid = \"subjects/software\"\nis = \"software\"\n\n[[domain]]\nid = \"projects/trader\"\nis = \"the bot\"\n";

fn registered(name: &str) -> PathBuf {
    let root = vault(name);
    fs::write(root.join("knowledge/domains.toml"), REGISTRY).unwrap();
    root
}

fn rejections(out: &Outcome) -> String {
    md::section_lines(&fs::read_to_string(&out.log).unwrap(), "Changes")
        .unwrap_or_default()
        .join("\n")
}

#[test]
fn a_new_page_outside_the_registry_is_refused() {
    let root = registered("outside");
    let out = run(
        &root,
        &[
            op("create", "knowledge/software/gw.md", &article("gw", "b")),
            op("create", "knowledge/core/x.md", &article("x", "b")),
            // Negative control: the same page under a registered domain applies.
            op(
                "create",
                "knowledge/subjects/software/gw.md",
                &article("gw", "b"),
            ),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 2), "{}", rejections(&out));
    assert!(rejections(&out).contains("not under a registered domain"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_page_from_before_the_registry_is_still_updated_with_a_warning() {
    let root = registered("legacy");
    fs::create_dir_all(root.join("knowledge/software")).unwrap();
    fs::write(root.join("knowledge/software/old.md"), article("old", "b")).unwrap();
    let out = run(
        &root,
        &[op(
            "update",
            "knowledge/software/old.md",
            &article("old", "b and more"),
        )],
    )
    .unwrap();
    assert_eq!(out.updated, 1);
    let log = fs::read_to_string(&out.log).unwrap();
    assert!(
        log.contains("`knowledge/software/old.md`: not under a registered domain"),
        "{log}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_dated_slug_is_refused() {
    let root = registered("dated");
    let out = run(
        &root,
        &[
            op(
                "create",
                "knowledge/subjects/software/fleet-gotchas-2026-11-09.md",
                &article("f", "b"),
            ),
            op(
                "create",
                "knowledge/subjects/software/notes-2026-11.md",
                &article("n", "b"),
            ),
            // Negative control: a number that is not a date is a fine slug.
            op(
                "create",
                "knowledge/subjects/software/ubuntu-2404.md",
                &article("u", "b"),
            ),
            op(
                "create",
                "knowledge/subjects/software/cve-2024-12345.md",
                &article("c", "b"),
            ),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (2, 2), "{}", rejections(&out));
    assert!(rejections(&out).contains("the slug carries a date"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_core_page_must_link_its_canonical_doc() {
    let root = registered("canon");
    let out = run(
        &root,
        &[
            op(
                "create",
                "knowledge/core/ops/tags.md",
                &article("tags", "no link"),
            ),
            op(
                "create",
                "knowledge/core/ops/steam.md",
                &article("steam", "see LSD/release.md"),
            ),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 1), "{}", rejections(&out));
    assert!(rejections(&out).contains("links none of its canonical docs (LSD/release.md)"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_project_page_titled_like_a_core_topic_is_refused() {
    let root = registered("restate");
    fs::create_dir_all(root.join("knowledge/core/ops")).unwrap();
    fs::write(
        root.join("knowledge/core/ops/release-process.md"),
        article("Release process", "LSD/release.md"),
    )
    .unwrap();
    let out = run(
        &root,
        &[
            op(
                "create",
                "knowledge/projects/trader/release.md",
                &article("release-process", "b"),
            ),
            op(
                "create",
                "knowledge/projects/trader/risk.md",
                &article("Risk rules", "b"),
            ),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 1), "{}", rejections(&out));
    assert!(rejections(&out).contains("restates the core topic"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_cited_vault_source_must_be_listed_in_sources() {
    let root = vault("srcs");
    let dates_only = article("a", "b").replace("[journal/daily/2026-10-13.md]", "[2026-10-13]");
    let out = run(
        &root,
        &[
            op("create", "knowledge/a.md", &dates_only),
            op("create", "knowledge/b.md", &article("b", "b")),
        ],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 1), "{}", rejections(&out));
    assert!(rejections(&out).contains("`sources` does not list journal/daily/2026-10-13.md"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn domain_add_registers_writes_the_hub_and_the_schema_then_gates_apply() {
    let root = vault("add");
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    let d = |id: &str, aliases: &[&str]| Domain {
        id: id.into(),
        is: "what belongs here".into(),
        aliases: aliases.iter().map(|s| s.to_string()).collect(),
        canonical: vec!["LSD/ci.md".into()],
        repo_docs: Vec::new(),
    };
    registry::add(&p, &logger(&root), d("core/ops", &["release"]), today).unwrap();
    registry::add(&p, &logger(&root), d("subjects/biology", &[]), today).unwrap();
    // A name another domain has is refused, and nothing is written.
    let before = fs::read_to_string(registry::path(&p)).unwrap();
    assert!(registry::add(&p, &logger(&root), d("subjects/release", &[]), today).is_err());
    assert_eq!(fs::read_to_string(registry::path(&p)).unwrap(), before);

    let reg = registry::load(&p).unwrap().unwrap();
    assert_eq!(reg.domain.len(), 2);
    let hub = fs::read_to_string(root.join("knowledge/core/ops/index.md")).unwrap();
    assert!(hub.contains("- `LSD/ci.md`"), "{hub}");
    let schema = fs::read_to_string(root.join("knowledge/SCHEMA.md")).unwrap();
    assert!(
        schema.contains("- `core/ops`: what belongs here. Aliases: `release`."),
        "{schema}"
    );
    assert!(!schema.contains("{{domains}}"));
    // The new domain's name is a tag, and its hub passes the rules a write is held to.
    assert!(tag_vocab(Some(&reg)).contains("biology"));
    let compiled = hub.replacen(
        "\n---\n\n",
        "\nsources: [journal/daily/2026-10-13.md]\n---\n\n",
        1,
    ) + "\nA fact from the day.\n";
    let out = run(
        &root,
        &[op("update", "knowledge/core/ops/index.md", &compiled)],
    )
    .unwrap();
    assert_eq!((out.updated, out.rejected), (1, 0), "{}", rejections(&out));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_regenerates_the_readme_with_the_domain_index_and_the_health_line() {
    let root = registered("readme");
    let p = profile(&root);
    let page = "---\ntitle: Linux tips\nsummary: s\ntags: [software, howto]\nupdated: 2026-10-13\nsources: [journal/daily/2026-10-13.md]\n---\n\n# Linux tips\n\nA fact. [[knowledge/nowhere]]\n";
    let out = run(
        &root,
        &[op(
            "create",
            "knowledge/subjects/software/linux-tips.md",
            page,
        )],
    )
    .unwrap();
    assert_eq!((out.created, out.rejected), (1, 0), "{}", rejections(&out));

    let readme = fs::read_to_string(root.join("knowledge/README.md")).unwrap();
    assert!(!readme.contains("{{"), "{readme}");
    // One heading per kind present, in kind order, each domain linked to its hub.
    let core = readme
        .find("### Core: how we work\n\n- [[knowledge/core/ops/index]]: how we ship\n")
        .expect(&readme);
    let subjects = readme
        .find("- [[knowledge/subjects/software/index]]: software\n")
        .expect(&readme);
    let projects = readme
        .find("- [[knowledge/projects/trader/index]]: the bot\n")
        .expect(&readme);
    assert!(core < subjects && subjects < projects, "{readme}");
    assert!(!readme.contains("### References"), "{readme}");
    // The health line counts what lint counts (the page's dead link), and the README is not
    // one of the articles.
    assert_eq!(
        crate::knowledge_lint::lint(&p, &List::default())
            .unwrap()
            .articles,
        1
    );
    let today = chrono::Local::now().date_naive();
    let health = md::section_lines(&readme, "Health").unwrap().join("\n");
    assert_eq!(
            health,
            format!("- As of {today}: 1 article, lint 1 (broken_link 1), retired names not checked, last compiled [[knowledge/_log/2026/10/2026-10-13]], pending {} day(s).", pending(&p, today).len())
        );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_readme_without_a_registry_says_how_to_start_one() {
    let root = vault("readme-none");
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    write_readme(&p, &List::default(), today).unwrap();
    let readme = fs::read_to_string(root.join("knowledge/README.md")).unwrap();
    assert!(readme.contains("`notes knowledge domain add` writes `knowledge/domains.toml`"));
    assert!(readme.contains(
        "- As of 2026-11-19: 0 articles, lint 0, retired names not checked, nothing compiled yet."
    ));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_schema_without_a_registry_says_how_to_start_one() {
    let s = schema(None);
    assert!(s.contains("`notes knowledge domain add` writes `knowledge/domains.toml`"));
    assert!(!s.contains("{{domains}}"));
}

#[test]
fn morning_lists_each_log_once_then_says_when_it_last_compiled() {
    let root = vault("morning");
    run(
        &root,
        &[
            op("create", "knowledge/software/gw.md", &article("gw", "b")),
            op("create", "knowledge/x.txt", &article("x", "b")),
        ],
    )
    .unwrap();
    let p = profile(&root);
    // The log is what this test reads; with no page left there is no drift to report.
    fs::remove_file(root.join("knowledge/software/gw.md")).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();

    let lines = morning_lines(&p, Some("# yesterday\n"), today);
    assert_eq!(
        lines,
        "- Knowledge: 1 new, 0 updated (2026-10-13) [[knowledge/_log/2026/10/2026-10-13]]\n"
    );
    // Tomorrow's note sees today's note already listed it, and still links the log; the
    // day between has no log, so it is owed.
    let quiet = morning_lines(&p, Some(&lines), today + Duration::days(1));
    assert_eq!(
            quiet,
            "- Knowledge: nothing new (last compiled [[knowledge/_log/2026/10/2026-10-13]]); pending: 1 day(s)\n"
        );
    // The day after a quiet note, the log is still not listed again.
    assert_eq!(
        morning_lines(&p, Some(&quiet), today + Duration::days(2)),
        quiet.replace("1 day(s)", "2 day(s)")
    );
    // A note in the old per-log format is keyed the same way.
    let old =
        "- Knowledge: [[knowledge/_log/2026/10/2026-10-13]]\n  - new [[knowledge/software/gw]]\n";
    assert_eq!(
        morning_lines(&p, Some(old), today + Duration::days(1)),
        quiet
    );
    assert_eq!(
        morning_lines(&profile(&vault("empty")), None, today),
        "- Knowledge: nothing compiled yet\n"
    );
    let _ = fs::remove_dir_all(&root);
}

fn domain_op(id: &str, aliases: &[&str]) -> String {
    serde_json::json!({"op": "domain", "id": id, "is": "what goes here", "aliases": aliases, "sources": ["s1"]})
            .to_string()
}

#[test]
fn a_domain_op_registers_one_unless_its_name_is_taken_or_there_is_no_registry() {
    let root = vault("domain-op");
    // No registry: the first domain is the human's to make.
    let out = run(&root, &[domain_op("subjects/biology", &[])]).unwrap();
    assert_eq!((out.domains, out.rejected), (0, 1));
    assert!(
        rejections(&out).contains("registered by hand"),
        "{}",
        rejections(&out)
    );
    assert!(!registry::path(&profile(&root)).exists());
    let disp = |out: &Outcome| {
        md::section_lines(&fs::read_to_string(&out.log).unwrap(), DISPOSITIONS)
            .unwrap_or_default()
            .join("\n")
    };
    assert!(
        disp(&out).contains("rejected: every op citing it was refused"),
        "{}",
        disp(&out)
    );

    let root = vault("domain-op2");
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    let ops = Domain {
        id: "core/ops".into(),
        is: "how we run things".into(),
        aliases: vec!["release".into()],
        canonical: Vec::new(),
        repo_docs: Vec::new(),
    };
    registry::add(&p, &logger(&root), ops, today).unwrap();
    let out = run(
        &root,
        &[
            domain_op("subjects/biology", &["bio"]),
            domain_op("subjects/release", &[]),
        ],
    )
    .unwrap();
    assert_eq!((out.domains, out.rejected), (1, 1), "{}", rejections(&out));
    let log = rejections(&out);
    assert!(
        log.contains("- registered domain `subjects/biology`: what goes here (s1)"),
        "{log}"
    );
    assert!(
        log.contains("- rejected domain `subjects/release`"),
        "{log}"
    );
    // A source only a domain op cites went into that domain, not nowhere.
    assert!(
        disp(&out).contains("compiled into domain `subjects/biology`"),
        "{}",
        disp(&out)
    );
    let reg = registry::load(&p).unwrap().unwrap();
    let ids: Vec<&str> = reg.domain.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["core/ops", "subjects/biology"]);
    assert!(root.join("knowledge/subjects/biology/index.md").exists());
    let _ = fs::remove_dir_all(&root);
}

fn item(id: &str, path: &str, kind: GateKind, read: bool) -> Item {
    Item {
        id: id.into(),
        path: path.into(),
        kind,
        read: read.then(|| path.to_string()),
        ..Default::default()
    }
}

#[test]
fn every_gated_source_gets_a_disposition_and_todo_items_go_to_the_outbox() {
    let root = vault("dispositions");
    let p = profile(&root);
    let refs = "journal/refs/2026-10-13";
    let todo = Item {
        tasks: vec![
            vec!["- [ ] buy filament".into(), "  - PETG".into()],
            vec!["- [ ] fix the gate".into()],
        ],
        ..item("s3", &format!("{refs}/ingest.md"), GateKind::Todo, false)
    };
    let gate = Gate {
        date: "2026-10-13".into(),
        items: vec![
            item("s1", "journal/daily/2026-10-13.md", GateKind::Note, true),
            item("s2", &format!("{refs}/chat.md"), GateKind::Transcript, true),
            todo,
            Item {
                note: "generated by a tool".into(),
                ..item("s4", &format!("{refs}/_index.md"), GateKind::Index, false)
            },
        ],
    };
    let json = format!(
        r#"{{"date":"2026-10-13","sources":[{{"id":"s2","path":"{refs}/chat.md","excerpt":"","why":"a chat about lunch"}}],"ops":[{}]}}"#,
        op("create", "knowledge/software/gw.md", &article("gw", "body"))
    );
    let f = batch(&root, &json);
    let out = apply(
        &p,
        &logger(&root),
        &f,
        None,
        false,
        Some(&gate),
        &List::default(),
    )
    .unwrap();
    assert_eq!((out.created, out.routed), (1, 2));
    let log = fs::read_to_string(&out.log).unwrap();
    let lines = md::section_lines(&log, DISPOSITIONS).unwrap().join("\n");
    assert_eq!(
        lines,
        "- `s1` [[journal/daily/2026-10-13]]: compiled into [[knowledge/software/gw]]\n\
             - `s2` [[journal/refs/2026-10-13/chat]]: rejected: a chat about lunch\n\
             - `s3` [[journal/refs/2026-10-13/ingest]]: routed to outbox: 2 item(s)\n\
             - `s4` [[journal/refs/2026-10-13/_index]]: skipped: generated by a tool"
    );
    let outbox = fs::read_to_string(&p.outbox).unwrap();
    assert!(outbox.contains("- [ ] buy filament\n  - PETG"), "{outbox}");
    assert!(outbox.contains("- [ ] fix the gate"), "{outbox}");
    let added = || {
        fs::read_to_string(crate::ingest::path(&p))
            .unwrap_or_default()
            .matches(r#""action":"added","from":"outbox""#)
            .count()
    };
    assert_eq!(added(), 2, "each routed item is in the chain event log");

    // Trace a source by its path, and a day: both read the Dispositions.
    let today = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
    assert_eq!(
        trace(&p, &format!("{refs}/ingest.md"), today, false).unwrap(),
        0
    );
    assert_eq!(trace(&p, "2026-10-13", today, false).unwrap(), 0);
    assert_eq!(
        trace(&p, "journal/refs/2026-10-13/nope.md", today, false).unwrap(),
        1
    );
    assert_eq!(trace(&p, "2026-10-01", today, false).unwrap(), 1);

    // A second night with the same items routes nothing twice.
    let gate2 = Gate {
        date: "2026-10-14".into(),
        items: gate.items[2..3].to_vec(),
    };
    let f = batch(&root, r#"{"date":"2026-10-14","sources":[],"ops":[]}"#);
    let out = apply(
        &p,
        &logger(&root),
        &f,
        None,
        false,
        Some(&gate2),
        &List::default(),
    )
    .unwrap();
    assert_eq!(out.routed, 0);
    let log = fs::read_to_string(&out.log).unwrap();
    assert!(
        log.contains("- none: no source for the model to read"),
        "{log}"
    );
    assert!(
        log.contains("routed to outbox: 0 item(s), 2 already waiting there"),
        "{log}"
    );
    assert_eq!(added(), 2, "an item already waiting is not recorded again");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_gate_for_another_day_is_refused() {
    let root = vault("gate-date");
    let gate = Gate {
        date: "2026-10-12".into(),
        items: Vec::new(),
    };
    let f = batch(&root, r#"{"date":"2026-10-13","sources":[],"ops":[]}"#);
    let err = apply(
        &profile(&root),
        &logger(&root),
        &f,
        None,
        false,
        Some(&gate),
        &List::default(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("the gate is for 2026-10-12"),
        "{err}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_log_from_before_dispositions_is_rebuilt_from_its_sources_and_changes() {
    let old = "# Knowledge log\n\n## Changes\n- created [[knowledge/a]]: why (s1, s2)\n- updated [[knowledge/b]]: why (s2)\n\n## Sources\n\n### s1: [[journal/daily/2026-10-13]]\n> x\n\n### s2: `/home/u/.agent/sessions/w.md`\n\n### s3: [[journal/refs/2026-10-13/r]]\n";
    let (lines, rebuilt) = dispositions_of(old);
    assert!(rebuilt);
    assert_eq!(
            lines,
            [
                "- `s1` [[journal/daily/2026-10-13]]: compiled into [[knowledge/a]] (logged before dispositions)",
                "- `s2` `/home/u/.agent/sessions/w.md`: compiled into [[knowledge/a]], [[knowledge/b]] (logged before dispositions)",
                "- `s3` [[journal/refs/2026-10-13/r]]: read, and no op cites it (logged before dispositions)",
            ]
        );
}

#[test]
fn days_before_the_first_nightly_log_are_backfill_and_never_pending() {
    let root = vault("backfill");
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
    let put = |rel: &str| {
        let f = root.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, "a note\n").unwrap();
    };
    put("journal/daily_archive/2026/2026-10/2026-10-09.md");
    put("journal/permanent/20261008T1200-a-zettel.md");
    put("journal/daily/08-04-bak.md");
    // Names the runner never reads do not move the start.
    put("journal/meetings/2026-01-01-standup.md");
    put("journal/daily/2026-01-01-old.md");
    // No nightly log yet: nothing is behind it.
    assert!(backfill(&p).is_empty());
    run(&root, &[]).unwrap(); // 2026-10-13, the first nightly log
    let days = |v: Vec<NaiveDate>| v.iter().map(|d| d.to_string()).collect::<Vec<_>>();
    // From the oldest source (the zettel id), through the day before the nightly began.
    assert_eq!(
        days(backfill(&p)),
        [
            "2026-10-08",
            "2026-10-09",
            "2026-10-10",
            "2026-10-11",
            "2026-10-12"
        ]
    );
    let old = batch(&root, r#"{"date":"2026-10-08","sources":[],"ops":[]}"#);
    apply(
        &p,
        &logger(&root),
        &old,
        None,
        false,
        None,
        &List::default(),
    )
    .unwrap();
    let log = |d: &str| fs::read_to_string(root.join(format!("knowledge/_log/2026/10/{d}.md")));
    assert!(log("2026-10-08").unwrap().contains("\nbackfill: true\n"));
    assert!(!log("2026-10-13").unwrap().contains("backfill"));
    // The backfilled day is the first log now, and the nightly still counts from 10-13.
    assert_eq!(
        days(backfill(&p)),
        ["2026-10-09", "2026-10-10", "2026-10-11", "2026-10-12"]
    );
    assert_eq!(
        days(pending(&p, today)),
        [
            "2026-10-14",
            "2026-10-15",
            "2026-10-16",
            "2026-10-17",
            "2026-10-18",
            "2026-10-19"
        ]
    );
    // A backfill day is owed: trace says pending, not "no log".
    assert_eq!(trace(&p, "2026-10-10", today, false).unwrap(), 0);
    assert_eq!(trace(&p, "2026-10-07", today, false).unwrap(), 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn every_day_since_the_first_log_without_one_is_pending_however_old() {
    let root = vault("pending");
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
    // No log yet: only yesterday is owed.
    assert_eq!(pending(&p, today), [today - Duration::days(1)]);
    run(&root, &[]).unwrap(); // 2026-10-13
    let log = |d: &str| {
        let f = root.join(format!("knowledge/_log/2026/10/{d}.md"));
        fs::write(f, "# log\n").unwrap();
    };
    log("2026-10-15");
    log("2026-10-19");
    // `_log/originals/` holds copies, not logs.
    fs::create_dir_all(root.join("knowledge/_log/originals/2026")).unwrap();
    let days: Vec<String> = pending(&p, today).iter().map(|d| d.to_string()).collect();
    // 10-14 is six days back: there is no lookback cap.
    assert_eq!(
        days,
        ["2026-10-14", "2026-10-16", "2026-10-17", "2026-10-18"]
    );
    assert_eq!(trace(&p, "2026-10-14", today, false).unwrap(), 0);
    let _ = fs::remove_dir_all(&root);
}

const NUT: &str = "# NUT and power-loss recovery\n\n\
        The UPS drives a clean shutdown of the k3s nodes through upsmon over the network.\n\
        Set the shutdown delay on the UPS so the nodes finish draining their pods first.\n\
        A node that boots before the UPS reports a status waits for the netclient to settle.\n\
        Verify the whole path by pulling the mains plug while watching upsc on every node.\n\
        Never test the low battery threshold with the cluster carrying live production data.\n\
        Restore order matters: the control plane first, then the workers, then the storage.\n\
        The vendor firmware drops the netclient after a long outage until upsmon restarts.\n";

fn repo_page(sources: &str, body: &str) -> String {
    format!(
            "---\ntitle: UPS shutdown\nsummary: what holds for UPS shutdown\ntags: [software, reference]\nupdated: 2026-11-20\nsources: [{sources}]\n---\n\n# UPS shutdown\n\n{body}\n"
        )
}

fn repo_apply(root: &Path, content: &str, path: &str) -> (Outcome, Gate) {
    let doc = ".repos/home/docs/nut-ups.md";
    fs::create_dir_all(root.join(".repos/home/docs")).unwrap();
    fs::write(root.join(doc), NUT).unwrap();
    let gate = Gate {
        date: "2026-10-13".into(),
        items: vec![Item {
            sha: knowledge_repo::sha(NUT.as_bytes()),
            ..item("s1", doc, GateKind::Note, true)
        }],
    };
    let json = format!(
        r#"{{"date":"2026-10-13","sources":[],"ops":[{}]}}"#,
        op("create", path, content)
    );
    let f = batch(root, &json);
    let out = apply(
        &profile(root),
        &logger(root),
        &f,
        None,
        false,
        Some(&gate),
        &List::default(),
    )
    .unwrap();
    (out, gate)
}

#[test]
fn a_page_citing_a_repo_doc_may_quote_a_little_but_never_restate_it() {
    let ok = registered("repo-ok");
    let quote =
        "A node that boots before the UPS reports a status waits for the netclient to settle.\n\n\
            See [[.repos/home/docs/nut-ups|the runbook]].";
    let content = repo_page(".repos/home/docs/nut-ups", quote);
    let (out, _) = repo_apply(&ok, &content, "knowledge/subjects/software/ups.md");
    assert_eq!((out.created, out.rejected), (1, 0), "{}", rejections(&out));
    let _ = fs::remove_dir_all(&ok);

    // Negative control: the doc's body, line for line, is a copy.
    let copy = registered("repo-copy");
    let content = repo_page(".repos/home/docs/nut-ups", NUT);
    let (out, _) = repo_apply(&copy, &content, "knowledge/subjects/software/ups.md");
    assert_eq!((out.created, out.rejected), (0, 1));
    assert!(
        rejections(&out).contains("copies 7 lines"),
        "{}",
        rejections(&out)
    );
    let _ = fs::remove_dir_all(&copy);
}

#[test]
fn a_page_citing_a_repo_doc_may_not_land_under_projects() {
    let root = registered("repo-projects");
    let content = repo_page(".repos/home/docs/nut-ups", "A short note.");
    let (out, _) = repo_apply(&root, &content, "knowledge/projects/trader/ups.md");
    assert_eq!((out.created, out.rejected), (0, 1));
    assert!(
        rejections(&out).contains("under projects/*"),
        "{}",
        rejections(&out)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_repo_doc_the_model_rejects_with_a_reason_is_ledgered_as_rejected() {
    let root = registered("repo-ledger-rejected");
    let kept = ".repos/home/docs/nut-ups.md";
    let index = ".repos/home/docs/index.md";
    fs::create_dir_all(root.join(".repos/home/docs")).unwrap();
    fs::write(root.join(kept), NUT).unwrap();
    fs::write(root.join(index), "# Index\n").unwrap();
    // Read and cited by no op, but with no reason given: not a judgement, so not rejected.
    let mute = ".repos/home/docs/mute.md";
    fs::write(root.join(mute), "# Mute\n").unwrap();
    let gate = Gate {
        date: "2026-10-13".into(),
        items: vec![
            Item {
                sha: knowledge_repo::sha(NUT.as_bytes()),
                ..item("s1", kept, GateKind::Note, true)
            },
            Item {
                sha: knowledge_repo::sha(b"# Index\n"),
                ..item("s2", index, GateKind::Note, true)
            },
            Item {
                sha: knowledge_repo::sha(b"# Mute\n"),
                ..item("s3", mute, GateKind::Note, true)
            },
        ],
    };
    let content = repo_page(".repos/home/docs/nut-ups", "A short note.");
    let json = format!(
        r#"{{"date":"2026-10-13","sources":[{{"id":"s2","path":"{index}","why":"a navigation index"}}],"ops":[{}]}}"#,
        op("create", "knowledge/subjects/software/ups.md", &content)
    );
    let f = batch(&root, &json);
    apply(
        &profile(&root),
        &logger(&root),
        &f,
        None,
        false,
        Some(&gate),
        &List::default(),
    )
    .unwrap();
    let ledger = fs::read_to_string(root.join("knowledge/_log/repo-docs.tsv")).unwrap();
    // Dated the day of the run, not the batch's: the rejected wait counts from the read.
    let today = chrono::Local::now().date_naive();
    assert_eq!(
        ledger,
        format!(
            "{index}\t{}\t{today}\trejected\n{mute}\t{}\t{today}\n{kept}\t{}\t{today}\n",
            gate.items[1].sha, gate.items[2].sha, gate.items[0].sha
        )
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_ledgers_every_repo_doc_the_gate_listed_and_a_dry_run_does_not() {
    let root = registered("repo-ledger");
    let content = repo_page(".repos/home/docs/nut-ups", "A short note.");
    let (_, gate) = repo_apply(&root, &content, "knowledge/subjects/software/ups.md");
    let ledger = fs::read_to_string(root.join("knowledge/_log/repo-docs.tsv")).unwrap();
    assert_eq!(
        ledger,
        format!(
            ".repos/home/docs/nut-ups.md\t{}\t{}\n",
            gate.items[0].sha,
            chrono::Local::now().date_naive()
        )
    );
    let _ = fs::remove_dir_all(&root);

    // A doc whose only op was refused stays pending: the engine did not get its knowledge.
    let bad = registered("repo-ledger-refused");
    let content = repo_page(".repos/home/docs/nut-ups", NUT);
    let (out, _) = repo_apply(&bad, &content, "knowledge/subjects/software/ups.md");
    assert_eq!(out.rejected, 1);
    assert!(!bad.join("knowledge/_log/repo-docs.tsv").exists());
    let _ = fs::remove_dir_all(&bad);

    // A vault with no gate (no sha) never writes one.
    let plain = registered("repo-ledger-none");
    run(
        &plain,
        &[op(
            "create",
            "knowledge/subjects/software/gw.md",
            &article("gw", "b"),
        )],
    )
    .unwrap();
    assert!(!plain.join("knowledge/_log/repo-docs.tsv").exists());
    let _ = fs::remove_dir_all(&plain);
}

#[test]
fn the_morning_line_counts_owed_days_and_drift() {
    let root = vault("morning-owed");
    run(
        &root,
        &[op(
            "create",
            "knowledge/software/gw.md",
            &article("gw", "b"),
        )],
    )
    .unwrap();
    let p = profile(&root);
    let today = NaiveDate::from_ymd_opt(2026, 10, 17).unwrap();
    // No registry, so the page is unregistered: one finding.
    assert_eq!(
            morning_lines(&p, None, today),
            "- Knowledge: 1 new, 0 updated (2026-10-13) [[knowledge/_log/2026/10/2026-10-13]]; pending: 3 day(s); drift: 1 (`notes knowledge lint`)\n"
        );
    let _ = fs::remove_dir_all(&root);
}
