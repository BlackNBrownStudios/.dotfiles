//! The picked entry's figures (`flow::figures`), the one description both hubs draw.
use super::*;
use crate::flow::figures::{figures, head, SHOWN_PROBLEMS};
use crate::view::{Kind as RowKind, Part, Tone};

/// Each part as the words it carries, a table as its rows' cells and a fold as its name then its
/// parts, so a test reads what a hub would draw.
fn said(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .flat_map(|p| match p {
            Part::Line { runs } => vec![runs
                .iter()
                .map(|r| r.text.full())
                .collect::<Vec<_>>()
                .join(" ")],
            Part::Tiles { tiles } => tiles
                .iter()
                .flat_map(|t| t.sub.iter().map(|r| r.text.full().to_string()))
                .collect(),
            Part::Keys { keys } => vec![format!("keys {keys}")],
            Part::Table(t) => t
                .rows
                .iter()
                .map(|r| {
                    r.cells
                        .iter()
                        .map(|c| c.value.as_str())
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .collect(),
            Part::Fold { name, parts, .. } => {
                let mut v = vec![format!("fold {}", name.full())];
                v.extend(said(parts));
                v
            }
            _ => vec![],
        })
        .collect()
}

fn table_of(parts: &[Part]) -> &crate::view::Table {
    parts
        .iter()
        .find_map(|p| match p {
            Part::Fold { parts, .. } => parts.iter().find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            }),
            _ => None,
        })
        .expect("a problems table")
}

#[test]
fn problems_are_a_count_and_the_newest_rows_and_only_an_item_links() {
    let r = build(Some(&queue()), Some(stuck()), &stages());
    let inbox = Pick::Node(node_at(&r, "inbox"));
    let parts = figures(inbox, Some(1));
    let words = said(&parts);
    assert!(
        words.contains(&"fold Problems, 24h 3".to_string()),
        "{words:?}"
    );
    assert!(words.contains(&"and 1 more".to_string()), "{words:?}");
    let t = table_of(&parts);
    assert_eq!(t.rows.len(), 2.min(SHOWN_PROBLEMS));
    assert_eq!(t.rows[0].cells[1].value, "failed no cause recorded");
    assert_eq!(t.rows[1].cells[1].value, "refused 4x no project");
    // The item opens its page; the line with none links nowhere.
    assert!(t.rows[0].cells[2]
        .href
        .as_deref()
        .is_some_and(|h| h.ends_with("ucp-412")));
    assert_eq!(t.rows[1].cells[2].href, None);
    // The cursor's row is the marked one; with no cursor none is.
    assert_eq!(t.rows[1].kind, RowKind::Sel);
    assert_eq!(t.rows[0].kind, RowKind::Plain);
    let none = figures(inbox, None);
    assert!(table_of(&none)
        .rows
        .iter()
        .all(|r| r.kind == RowKind::Plain));
}

#[test]
fn a_paused_link_says_why_its_path_and_its_key_and_a_state_has_neither() {
    let r = switched();
    let promote = Pick::Link(link_at(&r, "promote"));
    let words = said(&figures(promote, None));
    assert!(
        words.iter().any(|w| w.starts_with("Held by human since ")),
        "{words:?}"
    );
    assert!(words.iter().any(|w| w.starts_with("Path:")), "{words:?}");
    assert!(
        words.contains(&"keys H releases it".to_string()),
        "{words:?}"
    );
    // A session's claim is released by its holder: no key, and it says so.
    let land = said(&figures(Pick::Link(link_at(&r, "land")), None));
    assert!(
        land.contains(&"A session's claim: its holder releases it.".to_string()),
        "{land:?}"
    );
    assert!(land.iter().all(|w| !w.starts_with("keys")), "{land:?}");
    // NEGATIVE CONTROL: a state names no path, owner or key.
    let state = said(&figures(Pick::Node(node_at(&r, "running")), None));
    assert!(
        state
            .iter()
            .all(|w| !w.starts_with("Path:") && !w.starts_with("keys")),
        "{state:?}"
    );
}

#[test]
fn a_state_lists_the_moves_that_leave_it_and_a_stale_snapshot_says_how_old() {
    let mut r = build(Some(&queue()), Some(stuck()), &stages());
    let queued = Pick::Node(node_at(&r, "queued"));
    let parts = figures(queued, None);
    assert!(parts
        .iter()
        .any(|p| matches!(p, Part::Table(t) if t.id == "flow-moves" && !t.rows.is_empty())));
    r.age = Some(Shown::note("3h"));
    r.stale = true;
    r.as_of = Some("09:41".into());
    let parts = head(&r, Pick::Node(node_at(&r, "queued")));
    let Part::Tiles { tiles } = &parts[0] else {
        panic!("the snapshot's age is a tile")
    };
    assert_eq!(
        (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
        ("Snapshot age", "3h", Tone::Bad)
    );
    assert_eq!(tiles[0].sub[0].text.full(), "stale, as of 09:41");
    // NEGATIVE CONTROL: a rail that has not been read draws no snapshot note.
    r.reading = true;
    let words = said(&head(&r, Pick::Node(node_at(&r, "queued"))));
    assert!(
        words.iter().all(|w| !w.starts_with("Snapshot")),
        "{words:?}"
    );
    let parts = head(&r, Pick::Node(node_at(&r, "queued")));
    assert!(parts.iter().all(
        |p| !matches!(p, Part::Tiles { tiles } if tiles.iter().any(|t| t.label.full() == "Snapshot age"))
    ));
}

#[test]
fn a_subline_past_its_bound_needs_action_and_is_never_called_blocked() {
    let mut p = pipe(0.5);
    counted(&mut p);
    let i = p.steps.iter_mut().find(|s| s.stage == "inbox").unwrap();
    (i.in_24h, i.out_24h, i.score) = (Some(800), Some(48), Some(1.2));
    let r = build(Some(&queue()), Some(p), &stages());
    let parts = head(&r, Pick::Node(node_at(&r, "inbox")));
    let hot = parts.iter().find_map(|p| match p {
        Part::Tiles { tiles } => tiles.iter().find(|t| {
            t.sub
                .iter()
                .any(|r| r.text.full() == "past bound, +752 in 24h")
        }),
        _ => None,
    });
    let hot = hot.expect("the subline is a tile");
    assert_eq!(
        (hot.label.full(), hot.value.full(), hot.tone),
        ("State", "Needs action", Tone::Warn)
    );
}
