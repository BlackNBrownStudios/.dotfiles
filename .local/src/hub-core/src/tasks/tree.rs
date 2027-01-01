//! The board's tree: each row's epic title, each epic's [`Children`], and each row's place in
//! its project's tree (epic, story, subtask) for the `tree` chip, all from the rows' `parent`
//! links and `of/<id>` tags.

use super::{row_title, Children, Feed, Row, Under};
use crate::display::Shown;

/// How many `parent` links a row's place in the tree follows: the tree is three levels deep
/// (notes doctor checks it), so this only ends a cycle of `#of/` links.
// mechanism: a cycle guard past the tree's depth, no operator choice
const TREE_LINKS: usize = 8;

/// The reason dispatch's record gives a row it holds back while open rows hang under it
/// (`agent_core::board_count::says`).
const SPLIT: &str = "child";

impl Feed {
    /// Give every row its [`row_title`] (plan files under `home`), each row
    /// under an epic that epic's title, and each epic its [`Children`], counted over the open
    /// and the closed rows by their `of/<id>` tags (the closed count from `closed_of`, which no
    /// window cuts), then each row's place in the tree (`tree_order`).
    pub fn titles(&mut self, home: &str) {
        for r in self.rows.iter_mut().chain(&mut self.done) {
            let (title, summary) = row_title(home, &r.wire.text);
            (r.title, r.summary) = (Shown::name(&title), Shown::sub(&summary));
        }
        let by: std::collections::HashMap<(String, String), String> = self
            .rows
            .iter()
            .chain(&self.done)
            .filter_map(|r| {
                Some((
                    (r.wire.project.clone()?.to_lowercase(), r.wire.id.clone()?),
                    r.title.full().to_string(),
                ))
            })
            .collect();
        // The rows link (`Kind::Children`) is the `of/<id>` tag filter, so the count reads the
        // same tag: a row with a second `#of/` tag counts under each epic, and another project's
        // row counts too. A sub-epic lists on the epics chip, not among the epic's rows, so it is
        // not counted.
        let mut kids: std::collections::HashMap<String, Children> =
            std::collections::HashMap::new();
        for (r, closed) in self
            .rows
            .iter()
            .map(|r| (r, false))
            .chain(self.done.iter().map(|r| (r, true)))
            .filter(|(r, _)| !r.is_epic())
        {
            for e in r.wire.tags.iter().filter_map(|t| t.strip_prefix("of/")) {
                let c = kids.entry(e.to_lowercase()).or_default();
                if closed {
                    c.done += 1;
                } else {
                    c.open += 1;
                }
            }
        }
        for r in self.rows.iter_mut().chain(&mut self.done) {
            r.epic = match (r.wire.project.as_deref(), r.wire.parent.as_deref()) {
                (Some(p), Some(e)) => by.get(&(p.to_lowercase(), e.to_string())).cloned(),
                _ => None,
            };
            r.children = match (r.is_epic(), r.wire.id.as_deref()) {
                (true, Some(id)) => {
                    let id = id.to_lowercase();
                    let mut c = kids.get(&id).copied().unwrap_or_default();
                    if let Some(closed) = &self.closed_of {
                        c.done = closed.get(&id).copied().unwrap_or_default();
                    }
                    Some(c)
                }
                _ => None,
            };
        }
        self.tree_order();
    }

    /// Give each split row, one dispatch holds back as `child` (open rows hang under it), its
    /// `split`: the open rows under it by an `of/<id>` tag in its profile, each with what it waits
    /// on, else where it is (`bk-315 waiting on your answer: wf0AXZ; bk-316 started`), so a request
    /// whose work moved to its children says where that work is.
    pub fn split_waits(&mut self) {
        let mut under: std::collections::HashMap<(String, String), Vec<Under>> =
            std::collections::HashMap::new();
        for r in self.rows.iter().filter(|r| r.wire.state != "done") {
            let Some(id) = r.wire.id.as_deref() else {
                continue;
            };
            let row = Under {
                id: id.to_string(),
                state: r.state_word().to_string(),
                waits: r.wire.group.clone().filter(|_| r.in_group().is_some()),
            };
            for e in r.wire.tags.iter().filter_map(|t| t.strip_prefix("of/")) {
                let key = (r.wire.profile.clone(), e.to_lowercase());
                under.entry(key).or_default().push(row.clone());
            }
        }
        for r in &mut self.rows {
            let split = r.wire.group.as_ref().is_some_and(|g| g.reason == SPLIT);
            let key = (r.wire.id.as_deref().filter(|_| split))
                .map(|id| (r.wire.profile.clone(), id.to_lowercase()));
            r.under = key.and_then(|k| under.remove(&k)).unwrap_or_default();
        }
    }

    /// Give every row its `depth` and `tree` key: per project, the epics' trees first in sheet
    /// order, each row under its parent by the `parent` link (`#of/`), siblings in sheet order
    /// (section, then rank), then the loose rows, each with the rows under it. A parent in another
    /// project or profile, or on no sheet, or a cycle of links, leaves the row a root of its own.
    fn tree_order(&mut self) {
        type Key = (String, String, String);
        let place = |r: &Row| {
            let (section, rank) = r.sheet_key();
            format!("{section:02}{rank:020}")
        };
        // A closed epic leaves the epics section but keeps its type, and its open rows its tree.
        let epic = |r: &Row| r.is_epic() || agent_core::rows::is_epic(r.wire.r#type.as_deref());
        let at = |r: &Row| -> Option<Key> {
            Some((
                r.wire.profile.clone(),
                r.wire.project.as_deref()?.to_lowercase(),
                r.wire.id.as_deref()?.to_lowercase(),
            ))
        };
        let nodes: std::collections::HashMap<Key, (Option<String>, String, bool)> = self
            .rows
            .iter()
            .chain(&self.done)
            .filter_map(|r| Some((at(r)?, (r.wire.parent.clone(), place(r), epic(r)))))
            .collect();
        for r in self.rows.iter_mut().chain(&mut self.done) {
            let project = r.wire.project.as_deref().unwrap_or_default().to_lowercase();
            let mut path = vec![place(r)];
            let mut up = r.wire.parent.clone();
            // A tree under an epic lists before the loose rows; one under a plain row stays with it.
            let mut epic_root = epic(r);
            while let Some(id) = up.take() {
                if path.len() > TREE_LINKS {
                    // A cycle of `#of/` links: the row is a root of its own.
                    path.truncate(1);
                    epic_root = epic(r);
                    break;
                }
                let key = (r.wire.profile.clone(), project.clone(), id.to_lowercase());
                if let Some((next, p, epic)) = nodes.get(&key) {
                    path.push(p.clone());
                    up = next.clone();
                    epic_root = *epic;
                }
            }
            r.depth = path.len() - 1;
            let loose = !epic_root;
            path.reverse();
            r.tree = format!(
                "{}/{project}/{}/{}",
                r.wire.profile,
                u8::from(loose),
                path.join("/")
            );
        }
    }
}
