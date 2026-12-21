use super::*;
use std::collections::HashMap;

const SINCE: i64 = 1_794_384_000; // 2026-11-11

/// A lab version rolled after the day, as the roll froze it; `uncut` is its stamp.
fn lab(version: &str, prs: Vec<u64>, uncut: Option<&str>) -> LabVersion {
    LabVersion {
        version: version.into(),
        state: "shipped".into(),
        rolled: Some(SINCE + 5),
        prs,
        provenance: "flow".into(),
        uncut: uncut.map(Into::into),
    }
}

/// The lab findings of an app whose line has one tag, app-v0.6.1, shipping PRs 5 and 6.
fn lab_findings(list: Vec<LabVersion>) -> Vec<String> {
    lab_findings_on(list, vec![])
}

/// The same, with `more` tags on the line too.
fn lab_findings_on(list: Vec<LabVersion>, mut more: Vec<Tag>) -> Vec<String> {
    let next = Tag {
        tag: "app-v0.6.1".into(),
        version: "0.6.1".into(),
        at: Some(SINCE + 20),
        prs: vec![5, 6],
        ..Default::default()
    };
    more.push(next);
    let line = Line {
        kind: "release".into(),
        repo: Some("Acme/app".into()),
        tags: more,
        ..Default::default()
    };
    let links = Links {
        since: SINCE,
        versions: HashMap::from([("app".to_string(), Versions { list, error: None })]),
        ..Default::default()
    };
    let lines = HashMap::from([("app".to_string(), line)]);
    let live = HashMap::new();
    let g = Graph::new(Inputs {
        lines: &lines,
        channels: &[],
        items: &[],
        prs: &[],
        live: &live,
        registry: None,
        since: SINCE,
        run_tags: &[],
    });
    let facts = Facts {
        links: Some(&links),
        ..Default::default()
    };
    let found = g.check(&facts, SINCE + 5000);
    found
        .into_iter()
        .filter(|l| l.starts_with("app lab "))
        .collect()
}

#[test]
fn a_version_recorded_closed_uncut_needs_no_tag_and_its_rows_ship_in_the_next() {
    let cut = || lab("v0.6.1", vec![], None);
    // Recorded uncut with its rows moved to v0.6.1: nothing to name.
    let recorded = lab_findings(vec![lab("v0.6.0", vec![5, 6], Some("v0.6.1")), cut()]);
    assert_eq!(recorded, Vec::<String>::new());
    // Negative control: the same roll with no record still wants a tag, and its rows shipped later.
    assert_eq!(
        lab_findings(vec![lab("v0.6.0", vec![5, 6], None), cut()]),
        [
            "app lab v0.6.0: no tag of the line",
            "app lab v0.6.0: row PR #5 shipped in app-v0.6.1",
            "app lab v0.6.0: row PR #6 shipped in app-v0.6.1",
        ]
    );
    // Negative control: any other untagged roll is still named, and so is a row in no tag.
    assert_eq!(
        lab_findings(vec![
            lab("v0.6.0", vec![5, 7], Some("v0.6.1")),
            lab("v0.7.0", vec![], None),
            cut(),
        ]),
        [
            "app lab v0.6.0: row PR #7 is in no tag of the line",
            "app lab v0.7.0: no tag of the line",
        ]
    );
    // Negative control: a row that shipped past the version the record names is still named.
    assert_eq!(
        lab_findings(vec![lab("v0.6.0", vec![5], Some("v0.5.9")), cut()]),
        ["app lab v0.6.0: row PR #5 shipped in app-v0.6.1"]
    );
    // A stamp on a version the line did cut is stale: its rows are held to its own tag.
    let cut_0_6_0 = Tag {
        tag: "app-v0.6.0".into(),
        version: "0.6.0".into(),
        at: Some(SINCE + 10),
        prs: vec![8],
        ..Default::default()
    };
    assert_eq!(
        lab_findings_on(
            vec![lab("v0.6.0", vec![5], Some("v0.6.1")), cut()],
            vec![cut_0_6_0]
        ),
        ["app lab v0.6.0: row PR #5 shipped in app-v0.6.1"]
    );
}
