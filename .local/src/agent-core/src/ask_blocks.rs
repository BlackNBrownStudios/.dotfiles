//! What an ask blocks: the open board rows and active queue items that wait on it, transitively.
//! A row gated `#ask/<id>[/<option>...]` and an item held `ask:<id>` wait on the ask itself; a row
//! tagged `#after/<row>` and an item whose `after:` names a slug wait on that row or item; an item
//! and the board row it works are one piece of work. The ask's own `task` (its asker's item or row)
//! is not counted, since its wait is what the ask is, but the work behind it is.
//!
//! The one home of the count: agent-ask refuses a park and a sheet line on it (fleet `ask/due.rs`),
//! and hub-core's Needs you ranks by it, each feeding the rows and items it already read
//! (plan swift-panda P3).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// The waits, as rows and items are added; `Blocks::on` reads them.
#[derive(Default)]
pub struct Blocks {
    /// The open rows (bare ids, lower case).
    rows: HashSet<String>,
    /// Each active item's board row (bare id, lower case), when it works one.
    item_row: HashMap<String, String>,
    /// `(what waits, on what)`, each a node as `node` names it before items fold into their rows.
    edges: Vec<(String, String)>,
}

fn ask_node(id: &str) -> String {
    format!("a:{}", id.to_lowercase())
}

fn row_node(id: &str) -> String {
    format!("r:{}", id.to_lowercase())
}

fn item_node(slug: &str) -> String {
    format!("i:{slug}")
}

/// The bare row id of a `<project>:<id>` ref, or of a bare id.
fn bare_row(r: &str) -> &str {
    r.rsplit_once(':').map_or(r, |(_, id)| id)
}

impl Blocks {
    /// An open board row `id` with its tags as the feed reads them (`ask/<id>/...`, `after/<row>`).
    /// A done row waits on nothing: leave it out.
    pub fn row<S: AsRef<str>>(&mut self, id: &str, tags: &[S]) {
        if id.is_empty() {
            return;
        }
        self.rows.insert(id.to_lowercase());
        let me = row_node(id);
        for t in tags {
            let t = t.as_ref();
            if let Some(a) = t.strip_prefix("ask/") {
                let a = a.split('/').next().unwrap_or("");
                if !a.is_empty() {
                    self.edges.push((me.clone(), ask_node(a)));
                }
            } else if let Some(r) = t.strip_prefix("after/") {
                if !r.is_empty() {
                    self.edges.push((me.clone(), row_node(r)));
                }
            }
        }
    }

    /// An active queue item: its slug, the board row it works (`<project>:<id>` or a bare id), the
    /// asks it is held on and the slugs its `after:` names.
    pub fn item<A: AsRef<str>, B: AsRef<str>>(
        &mut self,
        slug: &str,
        row: Option<&str>,
        holds: &[A],
        after: &[B],
    ) {
        if slug.is_empty() {
            return;
        }
        if let Some(r) = row.map(bare_row).filter(|r| !r.is_empty()) {
            self.item_row.insert(slug.to_string(), r.to_lowercase());
        }
        let me = item_node(slug);
        for a in holds.iter().map(AsRef::as_ref).filter(|a| !a.is_empty()) {
            self.edges.push((me.clone(), ask_node(a)));
        }
        for s in after.iter().map(AsRef::as_ref).filter(|s| !s.is_empty()) {
            self.edges.push((me.clone(), item_node(s)));
        }
    }

    /// The node an item folds into: its board row's when that row is open, else its own.
    fn node(&self, n: &str) -> String {
        match n.strip_prefix("i:").and_then(|s| self.item_row.get(s)) {
            Some(r) if self.rows.contains(r) => row_node(r),
            _ => n.to_string(),
        }
    }

    /// Who waits on each node, items folded into their rows.
    fn waiters(&self) -> HashMap<String, Vec<String>> {
        let mut next: HashMap<String, Vec<String>> = HashMap::new();
        for (w, on) in &self.edges {
            let (w, on) = (self.node(w), self.node(on));
            if w != on {
                next.entry(on).or_default().push(w);
            }
        }
        next
    }

    /// The work waiting on ask `id`, transitively, each once: a row's id, or an item's slug when it
    /// works no open row; sorted. `task` is the ask's own (`task:`, an item slug or a row id): it is
    /// left out, and what waits on it is in.
    pub fn on(&self, id: &str, task: &str) -> Vec<String> {
        let next = self.waiters();
        let own = (!task.is_empty()).then(|| {
            if self.rows.contains(&task.to_lowercase()) {
                row_node(task)
            } else {
                self.node(&item_node(task))
            }
        });
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo: VecDeque<String> = VecDeque::from([ask_node(id)]);
        todo.extend(own.iter().cloned());
        while let Some(n) = todo.pop_front() {
            for w in next.get(&n).into_iter().flatten() {
                if seen.insert(w.clone()) {
                    todo.push_back(w.clone());
                }
            }
        }
        if let Some(o) = &own {
            seen.remove(o);
        }
        let named: BTreeSet<String> = seen
            .into_iter()
            .map(|n| n.split_once(':').map_or(n.clone(), |(_, v)| v.to_string()))
            .collect();
        named.into_iter().collect()
    }

    /// The work waiting on the rows and items gated or held on ask `id` itself: `on` without them.
    /// A decision sheet with any is a sheet one line of which other work waits behind.
    pub fn behind(&self, id: &str) -> Vec<String> {
        let me = ask_node(id);
        let direct: HashSet<String> = self
            .edges
            .iter()
            .filter(|(_, on)| *on == me)
            .map(|(w, _)| self.node(w))
            .map(|n| n.split_once(':').map_or(n.clone(), |(_, v)| v.to_string()))
            .collect();
        self.on(id, "")
            .into_iter()
            .filter(|n| !direct.contains(n))
            .collect()
    }
}

/// `n` names of `on`'s list, then how many more: "ar-1, ar-2 and 3 more".
pub fn named(list: &[String], n: usize) -> String {
    let head = list.iter().take(n).cloned().collect::<Vec<_>>().join(", ");
    match list.len().saturating_sub(n) {
        0 => head,
        more => format!("{head} and {more} more"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [&str; 0] = [];

    /// ar-8003's shape: P83's row gated on an ask, a chain of rows after it, and queued items
    /// after an item in review that an ask holds through its task.
    fn board() -> Blocks {
        let mut b = Blocks::default();
        b.row("ar-1", &["of/ar-0", "ask/PnwNaj"]);
        b.row("ar-2", &["after/ar-1"]);
        b.row("ar-3", &["after/ar-2"]);
        b.row("ar-9", &["ask/other/line"]);
        // ar-2's item is the same work as ar-2; an item after it counts once more.
        b.item("p2", Some("agent-runtime:ar-2"), &NONE, &NONE);
        b.item("p4", None, &NONE, &["p2"]);
        // An item held on the ask that works no row.
        b.item("held", None, &["pNWnAJ"], &NONE);
        // An item in review (its PR behind ask 96x), two queued after it.
        b.item("p18", Some("ar-18"), &NONE, &NONE);
        b.item("p19", None, &NONE, &["p18"]);
        b.item("p21", None, &NONE, &["p18", "p19"]);
        b
    }

    #[test]
    fn an_ask_blocks_its_gated_rows_held_items_and_everything_after_them_once() {
        let b = board();
        assert_eq!(b.on("pNWnAJ", ""), ["ar-1", "ar-2", "ar-3", "held", "p4"]);
        // the ask's own task is its wait, not counted; what waits after it is
        assert_eq!(b.on("96x", "p18"), ["p19", "p21"]);
        assert!(b.on("nothing", "").is_empty());
        assert!(b.on("nothing", "p21").is_empty());
    }

    #[test]
    fn behind_is_the_work_after_the_asks_own_rows() {
        let b = board();
        assert_eq!(b.behind("pnwnaj"), ["ar-2", "ar-3", "p4"]);
        assert!(
            b.behind("other").is_empty(),
            "a sheet line no work waits behind"
        );
    }

    #[test]
    fn a_cycle_ends_and_named_cuts_the_list() {
        let mut b = Blocks::default();
        b.row("x-1", &["ask/a", "after/x-2"]);
        b.row("x-2", &["after/x-1"]);
        assert_eq!(b.on("a", ""), ["x-1", "x-2"]);
        let l: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(named(&l, 2), "a, b and 1 more");
        assert_eq!(named(&l, 5), "a, b, c");
    }
}
