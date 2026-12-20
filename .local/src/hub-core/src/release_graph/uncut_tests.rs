use super::*;
use std::collections::HashMap;

#[test]
fn a_version_recorded_closed_uncut_needs_no_tag_and_its_rows_ship_in_the_next() {
    let since = 1_794_384_000; // 2026-11-11
    let now = since + 5000;
    let next = Tag {
        tag: "app-v0.6.1".into(),
        version: "0.6.1".into(),
        at: Some(since + 20),
        prs: vec![5, 6],
        ..Default::default()
    };
    let line = Line {
        kind: "release".into(),
        repo: Some("Acme/app".into()),
        tags: vec![next],
        ..Default::default()
    };
    let v = |version: &str, prs: Vec<u64>, uncut: Option<&str>| LabVersion {
        version: version.into(),
        state: "shipped".into(),
        rolled: Some(since + 5),
        prs,
        provenance: "flow".into(),
        uncut: uncut.map(Into::into),
    };
    let check = |list: Vec<LabVersion>| {
        let links = Links {
            since,
            versions: HashMap::from([("app".to_string(), Versions { list, error: None })]),
            ..Default::default()
        };
        let lines = HashMap::from([("app".to_string(), line.clone())]);
        let live = HashMap::new();
        let g = Graph::new(Inputs {
            lines: &lines,
            channels: &[],
            items: &[],
            prs: &[],
            live: &live,
            registry: None,
            since,
            run_tags: &[],
        });
        let facts = Facts {
            links: Some(&links),
            ..Default::default()
        };
        g.check(&facts, now)
            .into_iter()
            .filter(|l| l.starts_with("app lab "))
            .collect::<Vec<_>>()
    };
    let cut = v("v0.6.1", vec![], None);
    // Recorded uncut with its rows moved to v0.6.1: nothing to name.
    assert_eq!(
        check(vec![v("v0.6.0", vec![5, 6], Some("v0.6.1")), cut.clone()]),
        Vec::<String>::new()
    );
    // Negative control: the same roll with no record still wants a tag, and its rows shipped later.
    assert_eq!(
        check(vec![v("v0.6.0", vec![5, 6], None), cut.clone()]),
        [
            "app lab v0.6.0: no tag of the line",
            "app lab v0.6.0: row PR #5 shipped in app-v0.6.1",
            "app lab v0.6.0: row PR #6 shipped in app-v0.6.1",
        ]
    );
    // Negative control: any other untagged roll is still named, and so is a row in no tag or
    // one that shipped past the version the record names.
    assert_eq!(
        check(vec![
            v("v0.6.0", vec![5, 7], Some("v0.6.1")),
            v("v0.7.0", vec![], None),
            cut.clone()
        ]),
        [
            "app lab v0.6.0: row PR #7 is in no tag of the line",
            "app lab v0.7.0: no tag of the line",
        ]
    );
    assert_eq!(
        check(vec![v("v0.6.0", vec![5], Some("v0.5.9")), cut]),
        ["app lab v0.6.0: row PR #5 shipped in app-v0.6.1"]
    );
}
