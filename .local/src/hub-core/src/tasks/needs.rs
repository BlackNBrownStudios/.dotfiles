//! Home's Needs you list as rows of the board's `human` chip, so the Board counts and lists what waits on
//! the human from the one list Home does and never from a second count of its own. Home is built from the
//! board feed, so these rows join at the view: agent-web passes them beside its kept feed, the hub keeps
//! them in `Feed::needs`.

use agent_core::board_feed;

use super::{Feed, Row, OWNERS};
use crate::display::Shown;
use crate::home::{Home, Need};
use crate::links::Link;

/// The chip that lists what waits on the human: Home's Needs you, row for row.
pub const ON_YOU: &str = "human";

/// The section a need's row is in. No sheet has it, so it is not one of `SECTIONS`.
pub(super) const SECTION: &str = "needs";

/// What a need's row shows that no board row has.
#[derive(Clone, Debug, PartialEq)]
pub struct Waits {
    /// `Need::key`.
    pub key: String,
    /// Its kind and what it holds: `Question  session, 2 rows`.
    pub words: String,
    /// Where it is answered (`Need::link`).
    pub link: Link,
}

/// Each need as a row, in Home's order. It takes its project's profile from `f`, so one project's board
/// shows what waits there; a need in no listed project shows on the whole board alone.
pub fn rows(needs: &[Need], f: &Feed) -> Vec<Row> {
    let profile = |project: &str| {
        (f.projects.iter())
            .find(|p| p.project == project)
            .map_or_else(String::new, |p| p.profile.clone())
    };
    needs
        .iter()
        .map(|n| {
            let priority = n.score.as_ref().and_then(|s| s.priority.clone());
            let words = [n.need.label().to_string(), n.holds()];
            Row {
                wire: board_feed::Row {
                    profile: profile(&n.project),
                    project: (!n.project.is_empty()).then(|| n.project.clone()),
                    owner: Some(OWNERS[0].into()),
                    state: "open".into(),
                    section: Some(SECTION.into()),
                    id: Some(n.id.clone()),
                    text: n.text.full().into(),
                    raw: n.key(),
                    rank: n.rank as u64,
                    priority: priority.unwrap_or_default(),
                    ..Default::default()
                },
                title: n.text.clone(),
                queue_item: n.queue_item.clone(),
                need: Some(Waits {
                    key: n.key(),
                    words: words.join("  ").trim_end().to_string(),
                    link: n.link(),
                }),
                ..Row::default()
            }
        })
        .collect()
}

/// The rows a page draws from its read of Home, and what it says beside them when that read failed or
/// was partial, so a short list never reads as all of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub rows: Vec<Row>,
    pub unread: Option<Shown>,
}

impl Listed {
    pub fn of(home: Result<&Home, &str>, f: &Feed) -> Listed {
        match home {
            Ok(h) => Listed {
                rows: rows(&h.needs, f),
                unread: (!h.errors.is_empty()).then(|| {
                    let why: Vec<&str> = h.errors.iter().map(Shown::full).collect();
                    Shown::note_led("Needs you may be short", &why.join("; "))
                }),
            },
            Err(e) => Listed {
                rows: Vec::new(),
                unread: Some(Shown::note_led("Needs you was not read", e)),
            },
        }
    }
}
