//! Whether a wait would close a cycle: the one walk, for an item's `after:` (writers.rs) and for a row's
//! `after/` gate (returnverbs.rs, returnchain.rs). It follows what each item and board row waits on: an active
//! item's `after:`, by its slug or by a row it works, a queued item's taken rows and its own row's `after/`
//! gates, which hold it too (Eval::taken_wait), and an open row's `after/` gates. A wait on an item can
//! lead through the board and back, so neither half alone proves there is no cycle (ar-10810).

use super::board::{self, NOTES};
use super::owners;
use super::writers::row_shaped;
use super::{hold, store};
use crate::queue_item::Item;
use std::collections::HashMap;
use std::path::Path;

/// The words a wait can name the item in the file `f` by: its row's id, its slug, and the id of each row it takes.
pub(crate) fn names(f: &str) -> Vec<String> {
    let id = |r: &str| r.rsplit(':').next().unwrap_or("").to_string();
    let takes = hold::head(f, "takes");
    let mut out = vec![id(&hold::item_row(f)), hold::head(f, "slug")];
    out.extend(takes.split([' ', ',']).map(id));
    out.retain(|n| !n.is_empty());
    out
}

/// The path `own -> from -> ... -> <a name of own>` when what the word `from` names waits on the item that `own`
/// names (the first is the one shown); none when it does not, or when a read failed: only a proven cycle refuses.
pub(crate) fn cycle(dir: &Path, profile: &str, from: &str, own: &[String]) -> Option<String> {
    over(dir, from, own, |ids| board::open_waits(NOTES, profile, ids))
}

/// names for an add of `slug`, whose file is not written yet: an item can already wait on the row it works
/// (`row`, or `from: board:`) or on one of the rows it `takes`.
pub(crate) fn added(slug: &str, row: &str, from: &str, takes: &str) -> Vec<String> {
    let from = from.strip_prefix("board:").unwrap_or("");
    let rows = takes.split([' ', ',']).chain([row, from]);
    let ids = rows.map(|r| r.rsplit(':').next().unwrap_or(""));
    std::iter::once(slug)
        .chain(ids)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

/// The walk; `rows` gives the `after/` gates of the open rows among the ids it is asked for.
fn over(
    dir: &Path,
    from: &str,
    own: &[String],
    mut rows: impl FnMut(&[String]) -> HashMap<String, Vec<String>>,
) -> Option<String> {
    let items = owners::active_items(dir);
    let slugged = |s: &str| items.iter().any(|it| it.slug == s);
    // A finished item's slug can also be a row's id: an after: on it reads the item, and waits on nothing.
    let waits = |s: &&str| {
        slugged(s) || !row_shaped(s) || store::done_status(dir, s).is_none_or(|d| d.is_empty())
    };
    board::walk(from, own, |level| {
        level_waits(level, &items, slugged, waits, &mut rows)
    })
}

/// A queued item's own row: its gates hold the item, though not what other items on that row wait on.
fn own_row(it: &Item) -> Option<&str> {
    let key = it.row.rsplit(':').next().filter(|k| !k.is_empty())?;
    (it.state == "queued").then_some(key)
}

/// What each word of `level` waits on: an open row's gates, and what each active item it names waits on.
fn level_waits(
    level: &[String],
    items: &[Item],
    slugged: impl Fn(&str) -> bool,
    waits: impl Fn(&&str) -> bool,
    rows: &mut impl FnMut(&[String]) -> HashMap<String, Vec<String>>,
) -> HashMap<String, Vec<String>> {
    let named = |s: &str| -> Vec<&Item> {
        let by = |it: &&Item| match slugged(s) {
            true => it.slug == s,
            false => it.works(s),
        };
        items.iter().filter(by).collect()
    };
    let named: Vec<(&String, Vec<&Item>)> = level.iter().map(|s| (s, named(s))).collect();
    let mut ids: Vec<String> = level.iter().filter(|s| row_shaped(s)).cloned().collect();
    let own = named
        .iter()
        .flat_map(|(_, its)| its)
        .filter_map(|it| own_row(it));
    ids.extend(own.map(String::from));
    let gates = if ids.is_empty() {
        HashMap::new()
    } else {
        rows(&ids)
    };
    let mut on: HashMap<String, Vec<String>> = HashMap::new();
    for (s, its) in named {
        if let Some(g) = gates.get(s) {
            on.insert(s.clone(), g.clone());
        }
        for it in its {
            on.entry(s.clone())
                .or_default()
                .extend(item_waits(it, &waits, &gates));
        }
    }
    on
}

/// The words the item `it` waits on: its after:, and while queued its taken rows and its own row's gates.
fn item_waits(
    it: &Item,
    waits: impl Fn(&&str) -> bool,
    gates: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let takes = match it.state.as_str() {
        "queued" => it.takes.as_str(),
        _ => "",
    };
    let takes = takes
        .split_whitespace()
        .filter_map(|t| t.rsplit(':').next());
    let row_gates = own_row(it).and_then(|r| gates.get(r));
    let row_gates = row_gates.into_iter().flatten().map(String::as_str);
    let after = it.after.split_whitespace().filter(waits);
    after
        .chain(takes)
        .chain(row_gates)
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::fs;

    fn item(s: &Scratch, slug: &str, header: &str) {
        let q = s.0.join("queued");
        fs::create_dir_all(&q).unwrap();
        fs::write(
            q.join(format!("{slug}.md")),
            format!("slug: {slug}\n{header}---\nt\n"),
        )
        .unwrap();
    }

    fn own(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_cycle_is_found_through_items_rows_and_both() {
        let s = Scratch::new("waitpath");
        item(&s, "r1", "row: lv:lv-1\ntakes: lv:lv-2\n");
        item(&s, "r2", "row: lv:lv-3\nafter: lv-2\n");
        item(&s, "r3", "from: board:lv:lv-4\nafter: lv-50\n");
        // Two items work lv-5: the second one's wait counts too.
        item(&s, "r4", "row: lv:lv-5\n");
        item(&s, "r5", "row: lv:lv-6\ntakes: lv:lv-5\nafter: r2\n");
        // A queued item waits on the gates of a row it takes.
        item(&s, "r6", "row: lv:lv-7\ntakes: lv:lv-60\n");
        // And on the gates of its own row, with no takes: (ar-11125).
        item(&s, "r7", "row: lv:lv-8\n");
        let on = |ids: &[String]| {
            let all = [
                ("lv-50", "lv-51"),
                ("lv-51", "lv-1"),
                ("lv-60", "lv-4"),
                ("lv-8", "lv-2"),
            ];
            all.iter()
                .filter(|(id, _)| ids.iter().any(|i| i == id))
                .map(|(id, to)| (id.to_string(), vec![to.to_string()]))
                .collect()
        };
        let r1 = names(&s.0.join("queued/r1.md").display().to_string());
        assert_eq!(r1, own(&["lv-1", "r1", "lv-2"]));
        for (from, want) in [
            ("r2", Some("lv-1 -> r2 -> lv-2")),
            ("lv-3", Some("lv-1 -> lv-3 -> lv-2")),
            ("lv-5", Some("lv-1 -> lv-5 -> r2 -> lv-2")),
            // An item's row wait goes on through the board's gates, and a gated row's through its item.
            ("r3", Some("lv-1 -> r3 -> lv-50 -> lv-51 -> lv-1")),
            (
                "lv-60",
                Some("lv-1 -> lv-60 -> lv-4 -> lv-50 -> lv-51 -> lv-1"),
            ),
            (
                "r6",
                Some("lv-1 -> r6 -> lv-60 -> lv-4 -> lv-50 -> lv-51 -> lv-1"),
            ),
            ("r7", Some("lv-1 -> r7 -> lv-2")),
            ("r4", None),
            ("gone", None),
        ] {
            assert_eq!(over(&s.0, from, &r1, on).as_deref(), want, "{from}");
        }
        assert_eq!(over(&s.0, "lv-1", &own(&["r2", "lv-3"]), on), None);
        // An add that will take the row r3 waits on closes a cycle, by --takes, --row or --from alike.
        for add in [
            added("n", "", "", "lv:lv-49,lv-50"),
            added("n", "lv:lv-50", "", ""),
            added("n", "", "board:lv:lv-50", ""),
        ] {
            let path = over(&s.0, "r3", &add, on);
            assert_eq!(path.as_deref(), Some("n -> r3 -> lv-50"), "{add:?}");
        }
        assert_eq!(over(&s.0, "r3", &added("n", "", "human", ""), on), None);
    }

    #[test]
    fn an_add_closes_a_cycle_only_the_boards_gates_show() {
        let s = Scratch::new("waitpath-add");
        item(&s, "r3", "from: board:lv:lv-4\nafter: lv-50\n");
        item(&s, "r7", "row: lv:lv-8\n");
        let on = |ids: &[String]| {
            let all = [("lv-50", "lv-51"), ("lv-8", "lv-2")];
            all.iter()
                .filter(|(id, _)| ids.iter().any(|i| i == id))
                .map(|(id, to)| (id.to_string(), vec![to.to_string()]))
                .collect()
        };
        // An add that takes a row the item it waits on is held by, through its own row's after/ gate (r7: lv-8
        // waits on lv-2) or a row its after: names (r3: lv-50 waits on lv-51), is refused (ar-11569).
        for (from, takes, want) in [
            ("r7", "lv:lv-2", "n -> r7 -> lv-2"),
            ("r3", "lv:lv-51", "n -> r3 -> lv-50 -> lv-51"),
        ] {
            let add = added("n", "", "", takes);
            assert_eq!(over(&s.0, from, &add, on).as_deref(), Some(want), "{from}");
            assert_eq!(over(&s.0, from, &add, |_| HashMap::new()), None, "{from}");
        }
    }

    #[test]
    fn a_wait_on_a_finished_item_with_a_rows_id_ends_there() {
        let s = Scratch::new("waitpath-done");
        item(&s, "a", "after: lv-7\n");
        item(&s, "again", "row: lv:lv-7\nafter: own\n");
        assert!(over(&s.0, "a", &own(&["own"]), |_| HashMap::new()).is_some());
        fs::create_dir_all(s.0.join("done/2026-12-20")).unwrap();
        fs::write(
            s.0.join("done/2026-12-20/lv-7.md"),
            "slug: lv-7\nstatus: ok\nfinished: 2026-12-20T01:00:00Z\n---\nt\n",
        )
        .unwrap();
        assert_eq!(over(&s.0, "a", &own(&["own"]), |_| HashMap::new()), None);
    }
}
